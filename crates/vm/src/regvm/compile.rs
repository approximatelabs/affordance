use super::*;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

// ============================================================================
// Capture analysis
// ============================================================================

fn collect_captures_stmts(stmts: &[Stmt], out: &mut HashSet<Sym>) {
    for s in stmts {
        collect_captures_stmt(s, out);
    }
}

fn collect_captures_stmt(stmt: &Stmt, out: &mut HashSet<Sym>) {
    match stmt {
        Stmt::Let(_, e) | Stmt::Init(_, e) | Stmt::Return(e) | Stmt::Expr(e) | Stmt::Throw(e) => {
            collect_captures_expr(e, out);
        }
        Stmt::Assign(t, e) => {
            collect_captures_target(t, out);
            collect_captures_expr(e, out);
        }
        Stmt::LetPattern(p, e, _) => {
            collect_captures_pattern(p, out);
            collect_captures_expr(e, out);
        }
        Stmt::If(arms, els) => {
            for (c, b) in arms {
                collect_captures_expr(c, out);
                collect_captures_stmts(b, out);
            }
            if let Some(b) = els {
                collect_captures_stmts(b, out);
            }
        }
        Stmt::For(p, iter, body) => {
            collect_captures_pattern(p, out);
            collect_captures_expr(iter, out);
            collect_captures_stmts(body, out);
        }
        Stmt::While(c, body) | Stmt::DoWhile(body, c) => {
            collect_captures_expr(c, out);
            collect_captures_stmts(body, out);
        }
        Stmt::ForC(init, cond, upd, body) => {
            collect_captures_stmts(init, out);
            collect_captures_expr(cond, out);
            collect_captures_stmts(upd, out);
            collect_captures_stmts(body, out);
        }
        Stmt::Block(b) => collect_captures_stmts(b, out),
        Stmt::Declare(_) | Stmt::Line(_) | Stmt::Break(_) | Stmt::Continue(_) => {}
        Stmt::Labeled(_, inner) => collect_captures_stmt(inner, out),
        Stmt::Switch(disc, arms, _) => {
            collect_captures_expr(disc, out);
            for (cases, body) in arms {
                for e in cases {
                    collect_captures_expr(e, out);
                }
                collect_captures_stmts(body, out);
            }
        }
        Stmt::Try(body, _, catch, finally) => {
            collect_captures_stmts(body, out);
            if let Some(b) = catch {
                collect_captures_stmts(b, out);
            }
            if let Some(b) = finally {
                collect_captures_stmts(b, out);
            }
        }
        Stmt::AssignPattern(targets, expr) => {
            for t in targets {
                collect_captures_target(t, out);
            }
            collect_captures_expr(expr, out);
        }
    }
}

fn collect_captures_pattern(p: &Pattern, out: &mut HashSet<Sym>) {
    match p {
        Pattern::Name(_) => {}
        Pattern::Array(items, rest) => {
            for (p, d) in items.iter().flatten() {
                collect_captures_pattern(p, out);
                if let Some(e) = d {
                    collect_captures_expr(e, out);
                }
            }
            if let Some(r) = rest {
                collect_captures_pattern(r, out);
            }
        }
        Pattern::Object(items, _) => {
            for (k, p, d) in items {
                collect_captures_expr(k, out);
                collect_captures_pattern(p, out);
                if let Some(e) = d {
                    collect_captures_expr(e, out);
                }
            }
        }
    }
}

fn collect_captures_target(t: &Target, out: &mut HashSet<Sym>) {
    match t {
        Target::Var(_) => {}
        Target::Attr(b, _) => collect_captures_target(b, out),
        Target::Index(b, i) => {
            collect_captures_target(b, out);
            collect_captures_expr(i, out);
        }
        Target::Expr(e) => collect_captures_expr(e, out),
        Target::Private(b, _) => {
            out.insert(Rc::from("\0private.context"));
            collect_captures_target(b, out);
        }
    }
}

fn collect_captures_nodes(nodes: &[Node], out: &mut HashSet<Sym>) {
    for n in nodes {
        match n {
            Node::Text(_) | Node::Special { .. } => {}
            Node::Child(e) | Node::DynSpecial(e) | Node::TokId(e) => collect_captures_expr(e, out),
            Node::Call { attrs, children, .. } | Node::Builtin { attrs, children, .. } => {
                for a in attrs {
                    match &a.value {
                        AttrVal::Str(_) | AttrVal::Bare => {}
                        AttrVal::Expr(e) | AttrVal::Spread(e) => collect_captures_expr(e, out),
                    }
                }
                collect_captures_nodes(children, out);
            }
        }
    }
}

fn collect_captures_expr(expr: &Expr, out: &mut HashSet<Sym>) {
    match expr {
        Expr::Lit(_) | Expr::Var(_) => {}
        Expr::List(xs) => {
            for e in xs {
                collect_captures_expr(e, out);
            }
        }
        Expr::Map(ps) => {
            for (k, v) in ps {
                collect_captures_expr(k, out);
                collect_captures_expr(v, out);
            }
        }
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
        | Expr::Unary(_, b)
        | Expr::Await(b) => collect_captures_expr(b, out),
        Expr::Index(a, b)
        | Expr::OptIndex(a, b)
        | Expr::Bin(_, a, b)
        | Expr::And(a, b)
        | Expr::Or(a, b)
        | Expr::Nullish(a, b)
        | Expr::Comma(a, b) => {
            collect_captures_expr(a, out);
            collect_captures_expr(b, out);
        }
        Expr::Cond(c, a, b) => {
            collect_captures_expr(c, out);
            collect_captures_expr(a, out);
            collect_captures_expr(b, out);
        }
        Expr::Call(name, args) => {
            if &**name == "super" {
                out.insert(Rc::from("super"));
                out.insert(Rc::from("this"));
            }
            for a in args {
                collect_captures_expr(a, out);
            }
        }
        Expr::New(_, args) => {
            for a in args {
                collect_captures_expr(a, out);
            }
        }
        Expr::Method(b, _name, args) | Expr::OptMethod(b, _name, args) => {
            if matches!(b.as_ref(), Expr::Var(v) if &**v == "super") {
                out.insert(Rc::from("super"));
                out.insert(Rc::from("this"));
            }
            collect_captures_expr(b, out);
            for a in args {
                collect_captures_expr(a, out);
            }
        }
        Expr::Apply(b, args) | Expr::OptApply(b, args) => {
            // Check inlineable 1-param IIFE: `((v) => expr)(arg)` does not capture `v` externally!
            if let Expr::Apply(..) = expr
                && let Some((param, body)) = inlineable_iife(b, args)
            {
                let mut inner = HashSet::new();
                collect_captures_expr(body, &mut inner);
                inner.remove(param);
                out.extend(inner);
                collect_captures_expr(&args[0], out);
                return;
            }
            collect_captures_expr(b, out);
            for a in args {
                collect_captures_expr(a, out);
            }
        }
        Expr::Lambda(l) => {
            for c in &l.captures {
                out.insert(c.clone());
            }
        }
        Expr::Template { tagged, parts } => {
            for p in parts {
                match p {
                    TplPart::Lit(_, nodes) => {
                        if *tagged {
                            collect_captures_nodes(nodes, out);
                        }
                    }
                    TplPart::Expr(e) => collect_captures_expr(e, out),
                }
            }
        }
        Expr::Markup(nodes) => collect_captures_nodes(nodes, out),
        Expr::Assign(t, _, e) => {
            collect_captures_target(t, out);
            collect_captures_expr(e, out);
        }
        Expr::Update(t, _, _) => collect_captures_target(t, out),
        Expr::Delete(t, key) => {
            collect_captures_target(t, out);
            collect_captures_expr(key, out);
        }
        Expr::Class(c) => {
            for l in c.ctor.iter().chain(c.members.iter().filter_map(|m| m.value.as_ref())) {
                for cap in &l.captures {
                    out.insert(cap.clone());
                }
            }
            if let Some(p) = &c.parent {
                collect_captures_expr(p, out);
            }
        }
        Expr::Private(b, _) => {
            out.insert(Rc::from("\0private.context"));
            collect_captures_expr(b, out);
        }
        Expr::PrivateMethod(b, _, args) => {
            out.insert(Rc::from("\0private.context"));
            collect_captures_expr(b, out);
            for a in args {
                collect_captures_expr(a, out);
            }
        }
    }
}

/// True if evaluating `expr` can suspend the current async activation via `await`
/// (does not descend into nested function/class bodies).
fn expr_has_await(expr: &Expr) -> bool {
    match expr {
        Expr::Await(_) => true,
        Expr::Lit(_) | Expr::Var(_) | Expr::Lambda(_) => false,
        Expr::Class(c) => c.parent.as_ref().is_some_and(expr_has_await),
        Expr::List(xs) => xs.iter().any(expr_has_await),
        Expr::Map(ps) => ps.iter().any(|(k, v)| expr_has_await(k) || expr_has_await(v)),
        Expr::Attr(b, _)
        | Expr::OptAttr(b, _)
        | Expr::Private(b, _)
        | Expr::Neg(b)
        | Expr::Not(b)
        | Expr::Truthy(b)
        | Expr::ToString(b)
        | Expr::Keys(b)
        | Expr::Typeof(b)
        | Expr::Spread(b)
        | Expr::Chain(b)
        | Expr::Unary(_, b) => expr_has_await(b),
        Expr::Index(a, b)
        | Expr::OptIndex(a, b)
        | Expr::Bin(_, a, b)
        | Expr::And(a, b)
        | Expr::Or(a, b)
        | Expr::Nullish(a, b)
        | Expr::Comma(a, b) => expr_has_await(a) || expr_has_await(b),
        Expr::Cond(c, a, b) => expr_has_await(c) || expr_has_await(a) || expr_has_await(b),
        Expr::Call(_, args) | Expr::New(_, args) => args.iter().any(expr_has_await),
        Expr::Apply(b, args)
        | Expr::OptApply(b, args)
        | Expr::Method(b, _, args)
        | Expr::OptMethod(b, _, args)
        | Expr::PrivateMethod(b, _, args) => expr_has_await(b) || args.iter().any(expr_has_await),
        Expr::Assign(t, _, e) => target_has_await(t) || expr_has_await(e),
        Expr::Update(t, _, _) => target_has_await(t),
        Expr::Delete(t, key) => target_has_await(t) || expr_has_await(key),
        Expr::Template { tagged, parts } => parts.iter().any(|p| match p {
            TplPart::Lit(_, nodes) => *tagged && nodes_have_await(nodes),
            TplPart::Expr(e) => expr_has_await(e),
        }),
        Expr::Markup(nodes) => nodes_have_await(nodes),
    }
}

fn target_has_await(t: &Target) -> bool {
    match t {
        Target::Var(_) => false,
        Target::Attr(b, _) | Target::Private(b, _) => target_has_await(b),
        Target::Index(b, i) => target_has_await(b) || expr_has_await(i),
        Target::Expr(e) => expr_has_await(e),
    }
}

fn nodes_have_await(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| match n {
        Node::Text(_) | Node::Special { .. } => false,
        Node::Child(e) | Node::DynSpecial(e) | Node::TokId(e) => expr_has_await(e),
        Node::Call { attrs, children, .. } | Node::Builtin { attrs, children, .. } => {
            attrs.iter().any(|a| match &a.value {
                AttrVal::Str(_) | AttrVal::Bare => false,
                AttrVal::Expr(e) | AttrVal::Spread(e) => expr_has_await(e),
            }) || nodes_have_await(children)
        }
    })
}

/// Detect `((v) => body)(arg)` (emitted by `jinja2tsx.py` for every Python `and`/`or`):
/// a single plain positional parameter, expression body, non-async, no `this`/`super`/`self_name`,
/// and `v` is not captured by any nested closure inside `body`.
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
    let mut inner_caps = HashSet::new();
    collect_captures_expr(body, &mut inner_caps);
    if inner_caps.contains(&l.params[0].name) {
        return None;
    }
    Some((&l.params[0].name, body))
}

/// True when `f` holds for `e` or for an expression inside it that runs when it does. The body of
/// a function made in it does not run with it, except where the function is called on the spot.
fn any_expr(e: &Expr, f: &mut dyn FnMut(&Expr) -> bool) -> bool {
    if f(e) {
        return true;
    }
    if let Expr::Apply(callee, _) = e
        && let Expr::Lambda(l) = &**callee
        && let LambdaBody::Expr(body) = &l.body
        && any_expr(body, f)
    {
        return true;
    }
    let mut found = false;
    e.children(&mut |child| {
        found = found
            || match child {
                Child::Expr(e) => any_expr(e, f),
                Child::Target(t) => any_in_target(t, f),
                Child::Nodes(nodes) => any_in_nodes(nodes, f),
            }
    });
    found
}

fn any_in_target(t: &Target, f: &mut dyn FnMut(&Expr) -> bool) -> bool {
    match t {
        Target::Var(_) => false,
        Target::Attr(base, _) | Target::Private(base, _) => any_in_target(base, f),
        Target::Index(base, key) => any_in_target(base, f) || any_expr(key, f),
        Target::Expr(e) => any_expr(e, f),
    }
}

fn any_in_nodes(nodes: &[Node], f: &mut dyn FnMut(&Expr) -> bool) -> bool {
    nodes.iter().any(|n| match n {
        Node::Text(_) | Node::Special { .. } => false,
        Node::Child(e) | Node::DynSpecial(e) | Node::TokId(e) => any_expr(e, f),
        Node::Call { attrs, children, .. } | Node::Builtin { attrs, children, .. } => {
            attrs.iter().any(|a| match &a.value {
                AttrVal::Str(_) | AttrVal::Bare => false,
                AttrVal::Expr(e) | AttrVal::Spread(e) => any_expr(e, f),
            }) || any_in_nodes(children, f)
        }
    })
}

/// True when evaluating `e` can give the local `name` another value. Only the function's own
/// code can do that to a local in a register: one that a closure mentions has a cell.
fn assigns(e: &Expr, name: &Sym) -> bool {
    any_expr(
        e,
        &mut |e| matches!(e, Expr::Assign(t, ..) | Expr::Update(t, ..) if matches!(&**t, Target::Var(n) if n == name)),
    )
}

fn mentions(e: &Expr, name: &Sym) -> bool {
    let mut found = false;
    Names(&mut |n| found |= n == name).expr(e);
    found
}

/// The names of a block that something in it, `stmts`, mentions before their initialization is
/// done. Only these can be read, or captured, while they are uninitialized.
fn seen_early<'a>(names: &'a [Sym], stmts: &[Stmt]) -> HashSet<&'a Sym> {
    let mut waiting: HashSet<&Sym> = names.iter().collect();
    let mut early = HashSet::new();
    let mut done = Vec::new();
    for s in stmts {
        if waiting.is_empty() {
            break;
        }
        Names(&mut |n| {
            if let Some(name) = waiting.take(n) {
                early.insert(name);
            }
        })
        .stmt(s);
        match s {
            Stmt::Init(n, _) => done.push(n.clone()),
            Stmt::LetPattern(p, _, true) => p.names(&mut done),
            _ => {}
        }
        for n in done.drain(..) {
            waiting.remove(&n);
        }
    }
    early.extend(waiting);
    early
}

/// True when the end of these statements is never reached: the last one leaves.
fn leaves(stmts: &[Stmt]) -> bool {
    let last = stmts.iter().rfind(|s| !matches!(s, Stmt::Line(_)));
    matches!(
        last,
        Some(Stmt::Return(_) | Stmt::Throw(_) | Stmt::Break(_) | Stmt::Continue(_))
    )
}

// ============================================================================
// Register bytecode compiler
// ============================================================================

fn pattern_binds_name(p: &Pattern, name: &Sym) -> bool {
    match p {
        Pattern::Name(n) => n == name,
        Pattern::Array(items, rest) => {
            items.iter().flatten().any(|(sub, _)| pattern_binds_name(sub, name))
                || rest.as_ref().is_some_and(|sub| pattern_binds_name(sub, name))
        }
        Pattern::Object(entries, rest) => {
            entries.iter().any(|(_, sub, _)| pattern_binds_name(sub, name)) || rest.as_ref().is_some_and(|n| n == name)
        }
    }
}

fn count_var_in_target(name: &Sym, t: &Target) -> usize {
    match t {
        Target::Var(n) => usize::from(n == name),
        Target::Attr(b, _) | Target::Private(b, _) => count_var_in_target(name, b),
        Target::Index(b, k) => count_var_in_target(name, b) + count_var_in_expr(name, k),
        Target::Expr(e) => count_var_in_expr(name, e),
    }
}

/// The most literals joined into one when compiling. (The parts of a longer sum are joined when
/// it runs.)
const JOINED: usize = 64;

/// The text of string literals joined with `+`, and how many instructions joining them takes.
/// `None` for any other expression, and for more than `depth` literals.
fn joined_text(expr: &Expr, depth: usize) -> Option<(Value, usize)> {
    match expr {
        Expr::Lit(text @ Value::Str(_)) => Some((text.clone(), 1)),
        Expr::Bin(BinOp::Add, a, b) if depth > 0 => {
            let (b, after) = joined_text(b, depth - 1)?;
            let (a, before) = joined_text(a, depth - 1)?;
            Some((crate::jsvalue::add(&a, &b).ok()?, before + after + 1))
        }
        _ => None,
    }
}

fn count_var_in_expr(name: &Sym, expr: &Expr) -> usize {
    match expr {
        Expr::Lit(_) => 0,
        Expr::Var(n) => usize::from(n == name),
        Expr::List(xs) => xs.iter().map(|e| count_var_in_expr(name, e)).sum(),
        Expr::Map(entries) => entries
            .iter()
            .map(|(k, v)| count_var_in_expr(name, k) + count_var_in_expr(name, v))
            .sum(),
        Expr::Attr(b, _)
        | Expr::OptAttr(b, _)
        | Expr::Private(b, _)
        | Expr::Neg(b)
        | Expr::Not(b)
        | Expr::Truthy(b)
        | Expr::ToString(b)
        | Expr::Keys(b)
        | Expr::Unary(_, b)
        | Expr::Typeof(b)
        | Expr::Chain(b)
        | Expr::Spread(b)
        | Expr::Await(b) => count_var_in_expr(name, b),
        Expr::Index(a, b)
        | Expr::OptIndex(a, b)
        | Expr::Bin(_, a, b)
        | Expr::And(a, b)
        | Expr::Or(a, b)
        | Expr::Nullish(a, b)
        | Expr::Comma(a, b) => count_var_in_expr(name, a) + count_var_in_expr(name, b),
        Expr::Cond(c, a, b) => count_var_in_expr(name, c) + count_var_in_expr(name, a) + count_var_in_expr(name, b),
        Expr::Call(n, args) | Expr::New(n, args) => {
            usize::from(n == name) + args.iter().map(|a| count_var_in_expr(name, a)).sum::<usize>()
        }
        Expr::Apply(c, args) | Expr::OptApply(c, args) => {
            count_var_in_expr(name, c) + args.iter().map(|a| count_var_in_expr(name, a)).sum::<usize>()
        }
        Expr::Method(b, _, args) | Expr::OptMethod(b, _, args) => {
            count_var_in_expr(name, b) + args.iter().map(|a| count_var_in_expr(name, a)).sum::<usize>()
        }
        Expr::Delete(t, key) => count_var_in_target(name, t) + count_var_in_expr(name, key),
        Expr::Assign(t, _, v) => count_var_in_target(name, t) + count_var_in_expr(name, v),
        Expr::Update(t, _, _) => count_var_in_target(name, t),
        Expr::Template { parts, .. } => parts
            .iter()
            .map(|p| match p {
                TplPart::Lit(..) => 0,
                TplPart::Expr(e) => count_var_in_expr(name, e),
            })
            .sum(),
        Expr::Lambda(l) => {
            if l.captures.iter().any(|c| c == name) || l.params.iter().any(|p| &p.name == name) {
                2
            } else {
                0
            }
        }
        _ => 2,
    }
}

fn rest_ok_target(r: &Sym, t: &Target, fixed_params: &[Sym]) -> bool {
    match t {
        Target::Var(n) => n != r,
        Target::Attr(b, _) | Target::Private(b, _) => rest_ok_target(r, b, fixed_params),
        Target::Index(b, k) => rest_ok_target(r, b, fixed_params) && rest_ok_expr(r, k, false, fixed_params),
        Target::Expr(e) => rest_ok_expr(r, e, false, fixed_params),
    }
}

fn rest_ok_expr(r: &Sym, expr: &Expr, allow_escape: bool, fixed_params: &[Sym]) -> bool {
    match expr {
        Expr::Lit(_) => true,
        Expr::Var(n) => n != r || allow_escape,
        Expr::Attr(b, field) => {
            if let Expr::Var(n) = &**b
                && n == r
            {
                return &**field == "length" || allow_escape;
            }
            rest_ok_expr(r, b, false, fixed_params)
        }
        Expr::Index(b, idx) => {
            if let Expr::Var(n) = &**b
                && n == r
            {
                return rest_ok_expr(r, idx, false, fixed_params);
            }
            rest_ok_expr(r, b, false, fixed_params) && rest_ok_expr(r, idx, false, fixed_params)
        }
        Expr::Call(n, args) => {
            if n == r {
                return false;
            }
            if args.len() == 1
                && let Expr::Spread(inner) = &args[0]
                && let Expr::Var(v) = &**inner
                && v == r
            {
                return fixed_params.iter().any(|p| p == n) || allow_escape;
            }
            args.iter().all(|a| rest_ok_expr(r, a, allow_escape, fixed_params))
        }
        Expr::Apply(c, args) => {
            if args.len() == 1
                && let Expr::Spread(inner) = &args[0]
                && let Expr::Var(v) = &**inner
                && v == r
                && !matches!(
                    &**c,
                    Expr::Attr(..) | Expr::Index(..) | Expr::OptAttr(..) | Expr::OptIndex(..)
                )
            {
                return rest_ok_expr(r, c, false, fixed_params);
            }
            rest_ok_expr(r, c, false, fixed_params)
                && args.iter().all(|a| rest_ok_expr(r, a, allow_escape, fixed_params))
        }
        Expr::Method(b, _, args) => {
            if let Expr::Var(n) = &**b
                && n == r
            {
                return allow_escape && args.iter().all(|a| rest_ok_expr(r, a, false, fixed_params));
            }
            rest_ok_expr(r, b, false, fixed_params)
                && args.iter().all(|a| rest_ok_expr(r, a, allow_escape, fixed_params))
        }
        Expr::New(n, args) => n != r && args.iter().all(|a| rest_ok_expr(r, a, allow_escape, fixed_params)),
        Expr::OptAttr(b, _) => rest_ok_expr(r, b, false, fixed_params),
        Expr::OptIndex(b, k) => rest_ok_expr(r, b, false, fixed_params) && rest_ok_expr(r, k, false, fixed_params),
        Expr::OptApply(c, args) | Expr::OptMethod(c, _, args) => {
            rest_ok_expr(r, c, false, fixed_params) && args.iter().all(|a| rest_ok_expr(r, a, false, fixed_params))
        }
        Expr::List(xs) => xs.iter().all(|x| rest_ok_expr(r, x, allow_escape, fixed_params)),
        Expr::Map(entries) => entries
            .iter()
            .all(|(k, v)| rest_ok_expr(r, k, false, fixed_params) && rest_ok_expr(r, v, allow_escape, fixed_params)),
        Expr::Neg(b)
        | Expr::Not(b)
        | Expr::Truthy(b)
        | Expr::ToString(b)
        | Expr::Keys(b)
        | Expr::Unary(_, b)
        | Expr::Typeof(b)
        | Expr::Chain(b)
        | Expr::Spread(b) => rest_ok_expr(r, b, allow_escape, fixed_params),
        Expr::Bin(_, a, b) | Expr::And(a, b) | Expr::Or(a, b) | Expr::Nullish(a, b) | Expr::Comma(a, b) => {
            rest_ok_expr(r, a, allow_escape, fixed_params) && rest_ok_expr(r, b, allow_escape, fixed_params)
        }
        Expr::Cond(c, a, b) => {
            rest_ok_expr(r, c, false, fixed_params)
                && rest_ok_expr(r, a, allow_escape, fixed_params)
                && rest_ok_expr(r, b, allow_escape, fixed_params)
        }
        Expr::Assign(t, _, v) => rest_ok_target(r, t, fixed_params) && rest_ok_expr(r, v, false, fixed_params),
        Expr::Update(t, _, _) => rest_ok_target(r, t, fixed_params),
        Expr::Delete(t, key) => rest_ok_target(r, t, fixed_params) && rest_ok_expr(r, key, false, fixed_params),
        Expr::Template { parts, .. } => parts.iter().all(|p| match p {
            TplPart::Lit(..) => true,
            TplPart::Expr(e) => rest_ok_expr(r, e, false, fixed_params),
        }),
        Expr::Lambda(l) => !l.captures.iter().any(|c| c == r) && !l.params.iter().any(|p| &p.name == r),
        _ => false,
    }
}

fn rest_ok_stmts(r: &Sym, stmts: &[Stmt], fixed_params: &[Sym]) -> bool {
    for s in stmts {
        let ok = match s {
            Stmt::Line(_) | Stmt::Break(_) | Stmt::Continue(_) => true,
            Stmt::Let(n, e) | Stmt::Init(n, e) => n != r && rest_ok_expr(r, e, false, fixed_params),
            Stmt::LetPattern(p, e, _) => !pattern_binds_name(p, r) && rest_ok_expr(r, e, false, fixed_params),
            Stmt::Expr(e) | Stmt::Throw(e) => rest_ok_expr(r, e, false, fixed_params),
            Stmt::Return(e) => {
                rest_ok_expr(r, e, false, fixed_params)
                    || (count_var_in_expr(r, e) == 1 && rest_ok_expr(r, e, true, fixed_params))
            }
            Stmt::Block(b) => rest_ok_stmts(r, b, fixed_params),
            Stmt::If(branches, els) => {
                branches
                    .iter()
                    .all(|(c, b)| rest_ok_expr(r, c, false, fixed_params) && rest_ok_stmts(r, b, fixed_params))
                    && els.as_ref().is_none_or(|e| rest_ok_stmts(r, e, fixed_params))
            }
            Stmt::While(c, b) | Stmt::DoWhile(b, c) => {
                rest_ok_expr(r, c, false, fixed_params) && rest_ok_stmts(r, b, fixed_params)
            }
            Stmt::ForC(init, cond, step, body) => {
                rest_ok_stmts(r, init, fixed_params)
                    && rest_ok_expr(r, cond, false, fixed_params)
                    && rest_ok_stmts(r, step, fixed_params)
                    && rest_ok_stmts(r, body, fixed_params)
            }
            Stmt::For(p, iter, body) => {
                !pattern_binds_name(p, r)
                    && rest_ok_expr(r, iter, false, fixed_params)
                    && rest_ok_stmts(r, body, fixed_params)
            }
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    true
}

/// Returns the `...rest` parameter name if it is never captured, mutated, or aliased before return
/// so it can live as a virtual `(rest_start, rest_len)` window on `reg_stack`.
fn detect_virtual_rest(params: &[Param], stmts: &[Stmt], captured: &HashSet<Sym>) -> Option<Sym> {
    let rest = params.iter().find(|p| p.rest)?;
    if captured.contains(&rest.name) {
        return None;
    }
    let fixed: Vec<Sym> = params.iter().filter(|p| !p.rest).map(|p| p.name.clone()).collect();
    rest_ok_stmts(&rest.name, stmts, &fixed).then(|| rest.name.clone())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetKind {
    Loop,
    Switch,
    Block,
}

struct BreakTarget {
    label: Option<Sym>,
    kind: TargetKind,
    breaks: Vec<usize>,
    continues: Vec<usize>,
    iter_slot: Option<u16>,
    finally_depth: usize,
}

#[derive(Clone)]
enum PendingExit {
    Break(Option<Sym>),
    Continue(Option<Sym>),
}

struct FinallyCtx {
    kind_reg: u16,
    val_reg: u16,
    jumps_to_finally: Vec<usize>,
    exits: Vec<PendingExit>,
    iter_base: u16,
}

/// Whether a local has its value, wherever the code being compiled can mention it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Life {
    /// It has.
    Ready,
    /// It does not have it yet, and nothing mentions it before it does. Its initializer writes
    /// straight into its register, or makes its cell.
    Unseen,
    /// It may not have it, so every mention checks.
    Checked,
}

struct ScopeBinding {
    name: Sym,
    slot: LocalSlot,
    life: Life,
    /// Declared by a `switch`, where jumping to a case can pass the initialization of a name that
    /// the case mentions.
    from_switch: bool,
}

/// Where a loop starts, for the jump back to it.
#[derive(Clone, Copy)]
struct Start {
    pc: usize,
    /// How many instructions had been left out before it.
    left_out: usize,
}

struct Compiler {
    ops: Vec<RegOp>,
    /// Where an instruction of the plain form of the code was left out, because the instructions
    /// around it do its work: the position of the one that follows. What a loop costs counts
    /// them, so a loop runs out of fuel after the same number of iterations however well it is
    /// compiled.
    left_out: Vec<u32>,
    consts: Vec<Value>,
    syms: Vec<Sym>,
    sym_map: HashMap<Sym, u16>,
    lambdas: Vec<Rc<Lambda>>,
    classes: Vec<Rc<ClassDef>>,
    captures: Vec<CaptureSpec>,
    spreads: Vec<SpreadPlan>,
    map_spreads: Vec<MapSpreadPlan>,
    attr_plans: Vec<AttrPlan>,
    static_nodes: Vec<Vec<StaticNode>>,
    mount_specs: Vec<MountSpec>,
    handlers: Vec<TryHandler>,

    captured_names: HashSet<Sym>,
    virtual_rest_name: Option<Sym>,
    line_table: Vec<(u32, u32)>,
    scopes: Vec<Vec<ScopeBinding>>,
    next_reg: u16,
    max_reg: u16,
    /// Each time the registers in use reached a new high: the position of the next instruction, and
    /// how many registers there are from there on.
    highs: Vec<(u32, u16)>,
    next_cell: u16,
    next_iter: u16,
    active_iters: Vec<u16>,
    active_frags: u16,
    max_frags: u16,
    active_elems: u16,
    max_elems: u16,
    next_ic: u16,
    targets: Vec<BreakTarget>,
    finallies: Vec<FinallyCtx>,
    /// How many `try` statements enclose the code being compiled.
    tries: usize,
    opt_chains: Vec<Vec<usize>>,
    error: Option<String>,
}

impl Compiler {
    fn new(captured_names: HashSet<Sym>, virtual_rest_name: Option<Sym>) -> Self {
        Self {
            ops: Vec::new(),
            left_out: Vec::new(),
            consts: Vec::new(),
            syms: Vec::new(),
            sym_map: HashMap::new(),
            lambdas: Vec::new(),
            classes: Vec::new(),
            captures: Vec::new(),
            spreads: Vec::new(),
            map_spreads: Vec::new(),
            attr_plans: Vec::new(),
            static_nodes: Vec::new(),
            mount_specs: Vec::new(),
            handlers: Vec::new(),
            captured_names,
            virtual_rest_name,
            line_table: Vec::new(),
            scopes: vec![Vec::new()],
            next_reg: 0,
            max_reg: 0,
            highs: Vec::new(),
            next_cell: 0,
            next_iter: 0,
            active_iters: Vec::new(),
            active_frags: 0,
            max_frags: 0,
            active_elems: 0,
            max_elems: 0,
            next_ic: 0,
            targets: Vec::new(),
            finallies: Vec::new(),
            tries: 0,
            opt_chains: Vec::new(),
            error: None,
        }
    }

    fn fail(&mut self, msg: impl Into<String>) {
        if self.error.is_none() {
            self.error = Some(msg.into());
        }
    }

    fn is_failed(&self) -> bool {
        self.error.is_some()
    }

    fn checked_u16(&mut self, n: usize, what: &str) -> u16 {
        match u16::try_from(n) {
            Ok(v) if v < u16::MAX => v,
            _ => {
                self.fail(format!("RangeError: function exceeds bytecode compiler limit ({what})"));
                0
            }
        }
    }

    /// Note that `n` instructions of the code's plain form are not needed here.
    fn leave_out(&mut self, n: usize) {
        self.left_out.extend(std::iter::repeat_n(self.ops.len() as u32, n));
    }

    fn start(&self) -> Start {
        Start {
            pc: self.ops.len(),
            left_out: self.left_out.len(),
        }
    }

    /// The jump at `at` back to `start`, with the fuel one iteration costs: twice the
    /// instructions between them, counting those that were left out.
    fn jump_back(&self, at: usize, start: Start) -> RegOp {
        let left_out = self.left_out.partition_point(|&pc| pc as usize <= at) - start.left_out;
        let cost = (at - start.pc + left_out) * 2 + 2;
        RegOp::JumpBack(start.pc as u32, u32::try_from(cost).unwrap_or(u32::MAX))
    }

    fn alloc_reg(&mut self) -> u16 {
        let r = self.next_reg;
        if r >= u16::MAX - 2 {
            self.fail("RangeError: function exceeds bytecode register limit");
            return 0;
        }
        self.reserve_regs(1);
        r
    }

    fn reserve_regs(&mut self, n: u16) {
        self.next_reg += n;
        if self.next_reg > self.max_reg {
            self.max_reg = self.next_reg;
            self.highs.push((self.ops.len() as u32, self.max_reg));
        }
    }

    fn alloc_regs(&mut self, n: usize) -> u16 {
        let base = self.next_reg;
        if n >= (u16::MAX - 2) as usize || (base as usize) + n >= (u16::MAX - 2) as usize {
            self.fail("RangeError: function exceeds bytecode register limit");
            return 0;
        }
        self.reserve_regs(n as u16);
        base
    }

    fn sym(&mut self, s: &Sym) -> u16 {
        if let Some(&id) = self.sym_map.get(s) {
            return id;
        }
        let id = self.checked_u16(self.syms.len(), "symbol table");
        if self.is_failed() {
            return 0;
        }
        self.syms.push(s.clone());
        self.sym_map.insert(s.clone(), id);
        id
    }

    fn add_const(&mut self, v: Value) -> u16 {
        let id = self.checked_u16(self.consts.len(), "constant pool");
        if self.is_failed() {
            return 0;
        }
        self.consts.push(v);
        id
    }

    fn alloc_slot(&mut self, name: &Sym) -> LocalSlot {
        if self.captured_names.contains(name) {
            let c = self.next_cell;
            if c >= u16::MAX - 1 {
                self.fail("RangeError: function exceeds bytecode cell limit");
                return LocalSlot::Cell(0);
            }
            self.next_cell += 1;
            LocalSlot::Cell(c)
        } else {
            LocalSlot::Reg(self.alloc_reg())
        }
    }

    fn bind(&mut self, name: &Sym, slot: LocalSlot, life: Life, from_switch: bool) -> LocalSlot {
        self.scopes.last_mut().unwrap().push(ScopeBinding {
            name: name.clone(),
            slot,
            life,
            from_switch,
        });
        slot
    }

    fn declare_local(&mut self, name: &Sym, life: Life) -> LocalSlot {
        let slot = self.alloc_slot(name);
        self.bind(name, slot, life, false)
    }

    fn declare_switch_local(&mut self, name: &Sym) -> LocalSlot {
        let slot = self.alloc_slot(name);
        self.bind(name, slot, Life::Checked, true)
    }

    /// Declare a block's names at its start, where `rest` are the block's statements. A name that
    /// can be mentioned before it is initialized starts out marked as uninitialized, for the
    /// mention to find; the others need nothing until they are.
    fn declare_block(&mut self, names: &[Sym], rest: &[Stmt]) {
        let early = seen_early(names, rest);
        for n in names {
            if self.lookup_switch_predeclared(n).is_some() {
                continue;
            }
            if !early.contains(n) {
                self.declare_local(n, Life::Unseen);
                self.leave_out(1);
                continue;
            }
            match self.declare_local(n, Life::Checked) {
                LocalSlot::Reg(r) => self.ops.push(RegOp::LoadTdz(r)),
                LocalSlot::Cell(c) => self.ops.push(RegOp::InitCellTdz(c)),
            }
        }
    }

    /// Declare `name` with the value in `reg`, a register that stays reserved as long as the name
    /// is in scope: the register becomes the variable, unless a closure needs it in a cell.
    fn bind_reg(&mut self, name: &Sym, reg: u16) {
        if self.captured_names.contains(name) {
            if let LocalSlot::Cell(c) = self.declare_local(name, Life::Ready) {
                self.ops.push(RegOp::NewCell(c, reg));
            }
        } else {
            self.bind(name, LocalSlot::Reg(reg), Life::Ready, false);
        }
        self.leave_out(1);
    }

    fn lookup_switch_predeclared(&self, name: &Sym) -> Option<LocalSlot> {
        self.scopes
            .last()?
            .iter()
            .rev()
            .find(|b| &b.name == name && b.from_switch)
            .map(|b| b.slot)
    }

    fn binding(&self, name: &Sym) -> Option<&ScopeBinding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.iter().rev().find(|b| &b.name == name))
    }

    /// Where a local lives, and whether a mention of it must check that it is initialized.
    fn lookup_local(&self, name: &Sym) -> Option<(LocalSlot, bool)> {
        self.binding(name).map(|b| (b.slot, b.life == Life::Checked))
    }

    /// Note that a hoisted name has its value from here on. Returns where it lives, and its life
    /// so far.
    fn mark_initialized(&mut self, name: &Sym) -> Option<(LocalSlot, Life)> {
        let b = self
            .scopes
            .iter_mut()
            .rev()
            .find_map(|scope| scope.iter_mut().rev().find(|b| &b.name == name))?;
        let before = b.life;
        if !b.from_switch {
            b.life = Life::Ready;
        }
        Some((b.slot, before))
    }

    fn alloc_ic(&mut self) -> u16 {
        let id = self.next_ic;
        if id >= u16::MAX - 1 {
            self.fail("RangeError: function exceeds inline cache limit");
            return 0;
        }
        self.next_ic += 1;
        id
    }

    #[inline]
    fn is_virtual_rest_var(&self, name: &Sym) -> bool {
        self.virtual_rest_name.as_ref() == Some(name)
    }

    /// If `expr` is a plain non-TDZ local register variable, return its register directly so
    /// callers can read it without emitting a `Move` into a scratch register.
    fn plain_local_reg(&self, expr: &Expr) -> Option<u16> {
        if let Expr::Var(name) = expr
            && !self.is_virtual_rest_var(name)
            && let Some((LocalSlot::Reg(r), false)) = self.lookup_local(name)
        {
            return Some(r);
        }
        None
    }

    /// Evaluate `expr` into a register, reusing a plain local register when `allow_borrow` is true.
    fn eval_in_reg(&mut self, expr: &Expr, allow_borrow: bool) -> u16 {
        if allow_borrow && let Some(r) = self.plain_local_reg(expr) {
            return r;
        }
        let r = self.alloc_reg();
        self.emit_expr(expr, r);
        r
    }

    /// The register of a plain local, when evaluating `later` leaves its value alone: what reads
    /// the register after `later` then reads the value the local has now.
    fn held_local<'a>(&self, expr: &Expr, mut later: impl Iterator<Item = &'a Expr>) -> Option<u16> {
        let r = self.plain_local_reg(expr)?;
        let Expr::Var(name) = expr else { return None };
        (!later.any(|e| assigns(e, name))).then_some(r)
    }

    /// The left operand of an operator whose right operand is `b`.
    fn eval_left(&mut self, a: &Expr, b: &Expr) -> u16 {
        if let Some(r) = self.held_local(a, std::iter::once(b)) {
            if !self.is_pure_arg(b) {
                self.leave_out(1);
            }
            return r;
        }
        self.eval_in_reg(a, false)
    }

    /// Whether a local of the function lives in the register.
    fn is_local(&self, r: u16) -> bool {
        let mut locals = self.scopes.iter().flatten();
        locals.any(|b| matches!(b.slot, LocalSlot::Reg(slot) if slot == r))
    }

    /// Evaluate `expr` for the instruction that follows and writes `dst`: a plain local is read
    /// where it is, anything else is evaluated into `dst`.
    fn eval_or_borrow(&mut self, expr: &Expr, dst: u16) -> u16 {
        if let Some(r) = self.plain_local_reg(expr) {
            self.leave_out(1);
            return r;
        }
        self.emit_expr(expr, dst);
        dst
    }

    /// True when `expr` can be evaluated straight into the register of the local `name`: the
    /// register is written after everything that reads the local, and if something throws, the
    /// local is not seen again or has not been written.
    fn can_target(&self, name: &Sym, expr: &Expr) -> bool {
        let seen_after_throw = self.tries > 0;
        match expr {
            Expr::Lit(_)
            | Expr::Var(_)
            | Expr::List(_)
            | Expr::Map(_)
            | Expr::Attr(..)
            | Expr::OptAttr(..)
            | Expr::Index(..)
            | Expr::OptIndex(..)
            | Expr::Bin(..)
            | Expr::Call(..)
            | Expr::New(..)
            | Expr::Method(..)
            | Expr::OptMethod(..)
            | Expr::OptApply(..)
            | Expr::Lambda(_)
            | Expr::Markup(_)
            | Expr::Template { .. } => true,
            Expr::Apply(callee, args) => {
                inlineable_iife(callee, args).is_none_or(|(_, body)| self.can_target(name, body))
            }
            Expr::Not(x) | Expr::Truthy(x) | Expr::Typeof(x) | Expr::Chain(x) | Expr::Comma(_, x) => {
                self.can_target(name, x)
            }
            Expr::Cond(_, a, b) => self.can_target(name, a) && self.can_target(name, b),
            Expr::Neg(x) | Expr::Unary(_, x) | Expr::ToString(x) | Expr::Keys(x) | Expr::Await(x) => {
                !seen_after_throw && self.can_target(name, x)
            }
            Expr::And(a, b) | Expr::Or(a, b) | Expr::Nullish(a, b) => {
                !seen_after_throw && self.can_target(name, a) && self.can_target(name, b) && !mentions(b, name)
            }
            _ => false,
        }
    }

    /// Match `typeof x === "string"` (or `!==`, in either operand order) when `x` is safe to
    /// evaluate directly (i.e. not a potentially undeclared non-local `Expr::Var`).
    fn match_typeof_cmp<'a>(&self, op: BinOp, a: &'a Expr, b: &'a Expr) -> Option<(&'a Expr, JsType, bool)> {
        let eq = match op {
            BinOp::StrictEq | BinOp::Eq => true,
            BinOp::StrictNe | BinOp::Ne => false,
            _ => return None,
        };
        let (target, lit) = match (a, b) {
            (Expr::Typeof(x), Expr::Lit(Value::Str(s))) | (Expr::Lit(Value::Str(s)), Expr::Typeof(x)) => (&**x, &**s),
            _ => return None,
        };
        // Non-local `typeof undeclared` must not throw ReferenceError.
        if let Expr::Var(n) = target
            && self.lookup_local(n).is_none()
        {
            return None;
        }
        let ty = JsType::from_str(lit)?;
        Some((target, ty, eq))
    }

    /// Dragon-Book conditional jump codegen: emit control-flow jumps for `expr` that branch to
    /// the returned jump-patch list when `expr` evaluates to `jump_on_true`, falling through
    /// otherwise.
    /// True when `e` cannot throw, mutate any object property or binding, or invoke user code
    /// (`valueOf`/`toString`/getters) when evaluated.
    fn is_pure_arg(&self, e: &Expr) -> bool {
        match e {
            Expr::Lit(_) => true,
            Expr::Var(name) => self.lookup_local(name).is_some_and(|(_, tdz)| !tdz) || self.is_virtual_rest_var(name),
            Expr::Not(a) | Expr::Truthy(a) | Expr::Typeof(a) => self.is_pure_arg(a),
            Expr::Bin(BinOp::StrictEq | BinOp::StrictNe, a, b)
            | Expr::And(a, b)
            | Expr::Or(a, b)
            | Expr::Nullish(a, b) => self.is_pure_arg(a) && self.is_pure_arg(b),
            Expr::Cond(c, a, b) => self.is_pure_arg(c) && self.is_pure_arg(a) && self.is_pure_arg(b),
            Expr::List(xs) => xs.iter().all(|x| !matches!(x, Expr::Spread(_)) && self.is_pure_arg(x)),
            _ => false,
        }
    }

    fn emit_cond_jump(&mut self, expr: &Expr, jump_on_true: bool) -> Vec<usize> {
        match expr {
            Expr::Not(inner) => {
                self.leave_out(1);
                self.emit_cond_jump(inner, !jump_on_true)
            }
            Expr::Truthy(inner) => {
                self.leave_out(1);
                self.emit_cond_jump(inner, jump_on_true)
            }
            Expr::And(a, b) => {
                if !jump_on_true {
                    // Jump to false target if `a` is falsy OR `b` is falsy.
                    let mut jumps = self.emit_cond_jump(a, false);
                    jumps.extend(self.emit_cond_jump(b, false));
                    jumps
                } else {
                    // Fall through (skip) if `a` is falsy; jump to true target if `b` is truthy.
                    let skip = self.emit_cond_jump(a, false);
                    let jumps = self.emit_cond_jump(b, true);
                    let end = self.ops.len();
                    for j in skip {
                        self.patch_jump(j, end);
                    }
                    jumps
                }
            }
            Expr::Or(a, b) => {
                if jump_on_true {
                    // Jump to true target if `a` is truthy OR `b` is truthy.
                    let mut jumps = self.emit_cond_jump(a, true);
                    jumps.extend(self.emit_cond_jump(b, true));
                    jumps
                } else {
                    // Fall through (skip) if `a` is truthy; jump to false target if `b` is falsy.
                    let skip = self.emit_cond_jump(a, true);
                    let jumps = self.emit_cond_jump(b, false);
                    let end = self.ops.len();
                    for j in skip {
                        self.patch_jump(j, end);
                    }
                    jumps
                }
            }
            Expr::Bin(op, a, b) => {
                let saved = self.next_reg;
                if let Some((x, ty, eq)) = self.match_typeof_cmp(*op, a, b) {
                    let rx = self.eval_in_reg(x, true);
                    let at = self.ops.len();
                    let want_match = if eq { jump_on_true } else { !jump_on_true };
                    self.ops.push(if want_match {
                        RegOp::JumpIfType(rx, ty, 0)
                    } else {
                        RegOp::JumpIfNotType(rx, ty, 0)
                    });
                    self.leave_out(if eq { 1 } else { 2 });
                    self.next_reg = saved;
                    return vec![at];
                }
                match op {
                    BinOp::StrictEq | BinOp::StrictNe => {
                        let want_eq = if *op == BinOp::StrictEq {
                            jump_on_true
                        } else {
                            !jump_on_true
                        };
                        if let Some((other, is_undef)) = match (a.as_ref(), b.as_ref()) {
                            (Expr::Lit(Value::Undef), o) | (o, Expr::Lit(Value::Undef)) => Some((o, true)),
                            (Expr::Lit(Value::None), o) | (o, Expr::Lit(Value::None)) => Some((o, false)),
                            _ => None,
                        } {
                            let ro = self.eval_in_reg(other, true);
                            let at = self.ops.len();
                            self.ops.push(match (is_undef, want_eq) {
                                (true, true) => RegOp::JumpIfUndef(ro, 0),
                                (true, false) => RegOp::JumpIfNotUndef(ro, 0),
                                (false, true) => RegOp::JumpIfNull(ro, 0),
                                (false, false) => RegOp::JumpIfNotNull(ro, 0),
                            });
                            self.leave_out(2);
                            self.next_reg = saved;
                            return vec![at];
                        }
                        // A literal is compared where it is, whichever side it is on.
                        if let (o, Expr::Lit(v)) | (Expr::Lit(v), o) = (a.as_ref(), b.as_ref())
                            && matches!(v, Value::Str(_) | Value::Int(_) | Value::Float(_) | Value::Bool(_))
                        {
                            let ro = self.eval_in_reg(o, true);
                            let k = self.add_const(v.clone());
                            let at = self.ops.len();
                            self.ops.push(if want_eq {
                                RegOp::JumpIfConst(ro, k, 0)
                            } else {
                                RegOp::JumpIfNotConst(ro, k, 0)
                            });
                            self.leave_out(2);
                            self.next_reg = saved;
                            return vec![at];
                        }
                        let ra = self.eval_left(a, b);
                        let rb = self.eval_in_reg(b, true);
                        let at = self.ops.len();
                        self.ops.push(if want_eq {
                            RegOp::JumpIfStrictEq(ra, rb, 0)
                        } else {
                            RegOp::JumpIfStrictNe(ra, rb, 0)
                        });
                        self.leave_out(1);
                        self.next_reg = saved;
                        return vec![at];
                    }
                    BinOp::Lt => {
                        let ra = self.eval_left(a, b);
                        let rb = self.eval_in_reg(b, true);
                        let at = self.ops.len();
                        self.ops.push(if jump_on_true {
                            RegOp::JumpIfLt(ra, rb, 0)
                        } else {
                            RegOp::JumpIfNotLt(ra, rb, 0)
                        });
                        self.leave_out(1);
                        self.next_reg = saved;
                        return vec![at];
                    }
                    BinOp::InstanceOf => {
                        if let Expr::Var(name) = b.as_ref()
                            && self.lookup_local(name).is_none()
                            && !self.is_virtual_rest_var(name)
                        {
                            let ra = self.eval_left(a, b);
                            let sym = self.sym(name);
                            let ic = self.alloc_ic();
                            let at = self.ops.len();
                            self.ops.push(if jump_on_true {
                                RegOp::JumpIfInstanceOfGlobal(ra, sym, ic, 0)
                            } else {
                                RegOp::JumpIfNotInstanceOfGlobal(ra, sym, ic, 0)
                            });
                            self.leave_out(2);
                            self.next_reg = saved;
                            return vec![at];
                        }
                        let ra = self.eval_left(a, b);
                        let rb = self.eval_in_reg(b, true);
                        let at = self.ops.len();
                        self.ops.push(if jump_on_true {
                            RegOp::JumpIfInstanceOf(ra, rb, 0)
                        } else {
                            RegOp::JumpIfNotInstanceOf(ra, rb, 0)
                        });
                        self.leave_out(1);
                        self.next_reg = saved;
                        return vec![at];
                    }
                    _ => {}
                }
                self.jump_on_value(expr, jump_on_true)
            }
            _ => self.jump_on_value(expr, jump_on_true),
        }
    }

    /// A jump on whether `expr`'s value is truthy.
    fn jump_on_value(&mut self, expr: &Expr, jump_on_true: bool) -> Vec<usize> {
        let saved = self.next_reg;
        let c = self.alloc_reg();
        let c = self.eval_or_borrow(expr, c);
        let at = self.ops.len();
        self.ops.push(if jump_on_true {
            RegOp::JumpIfTruthy(c, 0)
        } else {
            RegOp::JumpIfFalsy(c, 0)
        });
        self.next_reg = saved;
        vec![at]
    }

    /// Point the forward jump at `at` to `target`.
    fn patch_jump(&mut self, at: usize, target: usize) {
        let t = target as u32;
        match &mut self.ops[at] {
            RegOp::Jump(p)
            | RegOp::JumpIfFalsy(_, p)
            | RegOp::JumpIfTruthy(_, p)
            | RegOp::JumpIfPresent(_, p)
            | RegOp::JumpIfUndef(_, p)
            | RegOp::JumpIfNotUndef(_, p)
            | RegOp::JumpIfNull(_, p)
            | RegOp::JumpIfNotNull(_, p)
            | RegOp::JumpIfType(_, _, p)
            | RegOp::JumpIfNotType(_, _, p)
            | RegOp::JumpIfStrictEq(_, _, p)
            | RegOp::JumpIfStrictNe(_, _, p)
            | RegOp::JumpIfConst(_, _, p)
            | RegOp::JumpIfNotConst(_, _, p)
            | RegOp::JumpIfLt(_, _, p)
            | RegOp::JumpIfNotLt(_, _, p)
            | RegOp::JumpIfInstanceOf(_, _, p)
            | RegOp::JumpIfNotInstanceOf(_, _, p)
            | RegOp::JumpIfInstanceOfGlobal(_, _, _, p)
            | RegOp::JumpIfNotInstanceOfGlobal(_, _, _, p)
            | RegOp::OptCheck(_, p)
            | RegOp::OptCall(_, _, _, _, p)
            | RegOp::OptCallSpread(_, _, _, p)
            | RegOp::OptCallWithRecv(_, _, _, _, _, p)
            | RegOp::OptCallWithRecvSpread(_, _, _, _, p)
            | RegOp::ElemOpenCall(_, _, _, _, _, p)
            | RegOp::ElemOpenBuiltin(_, _, _, _, p)
            | RegOp::IterNext(_, _, p) => *p = t,
            _ => unreachable!("invalid patch target"),
        }
    }

    fn emit_block(&mut self, stmts: &[Stmt]) {
        let saved_reg = self.next_reg;
        self.scopes.push(Vec::new());
        self.emit_stmts(stmts);
        self.scopes.pop();
        self.next_reg = saved_reg;
    }

    /// Statements that run in order in the current scope.
    fn emit_stmts(&mut self, stmts: &[Stmt]) {
        for (i, s) in stmts.iter().enumerate() {
            match s {
                Stmt::Declare(names) => self.declare_block(names, &stmts[i + 1..]),
                s => self.emit_stmt(s),
            }
            if self.is_failed() {
                return;
            }
        }
    }

    fn emit_return_val(&mut self, val_reg: u16) {
        if let Some(fin) = self.finallies.last_mut() {
            let iter_base = fin.iter_base;
            let fin_val = fin.val_reg;
            let fin_kind = fin.kind_reg;
            if val_reg != fin_val {
                self.ops.push(RegOp::Move(fin_val, val_reg));
            }
            for &it in self.active_iters.iter().rev() {
                if it >= iter_base {
                    self.ops.push(RegOp::IterEnd(it));
                }
            }
            self.ops.push(RegOp::LoadInt(fin_kind, 1));
            let at = self.ops.len();
            self.ops.push(RegOp::Jump(0));
            self.finallies.last_mut().unwrap().jumps_to_finally.push(at);
        } else {
            for &it in self.active_iters.iter().rev() {
                self.ops.push(RegOp::IterEnd(it));
            }
            self.ops.push(RegOp::Return(val_reg, 0));
        }
    }

    fn emit_break_or_continue(&mut self, is_break: bool, label: Option<Sym>) {
        let target_idx = self.targets.iter().rposition(|t| {
            if is_break {
                match &label {
                    None => t.kind != TargetKind::Block,
                    Some(lbl) => t.label.as_ref() == Some(lbl),
                }
            } else {
                t.kind == TargetKind::Loop
                    && match &label {
                        None => true,
                        Some(lbl) => t.label.as_ref() == Some(lbl),
                    }
            }
        });
        let Some(ti) = target_idx else {
            self.fail(if is_break {
                "SyntaxError: illegal break statement"
            } else {
                "SyntaxError: illegal continue statement"
            });
            return;
        };
        let target_fin_depth = self.targets[ti].finally_depth;
        if self.finallies.len() > target_fin_depth {
            let iter_base = self.finallies.last().unwrap().iter_base;
            for &it in self.active_iters.iter().rev() {
                if it >= iter_base {
                    self.ops.push(RegOp::IterEnd(it));
                }
            }
            let fin = self.finallies.last_mut().unwrap();
            let exit = if is_break {
                PendingExit::Break(label)
            } else {
                PendingExit::Continue(label)
            };
            let tag = 3 + fin.exits.len() as i32;
            fin.exits.push(exit);
            let fin_kind = fin.kind_reg;
            self.ops.push(RegOp::LoadInt(fin_kind, tag));
            let at = self.ops.len();
            self.ops.push(RegOp::Jump(0));
            self.finallies.last_mut().unwrap().jumps_to_finally.push(at);
            return;
        }
        // Close any `for-of` iterators strictly nested inside the target (`ti`'s own `IterEnd`
        // runs at `ti`'s `end_pc` for breaks, or stays open for continues).
        let to_close: Vec<u16> = self.targets[ti + 1..].iter().filter_map(|t| t.iter_slot).collect();
        for it in to_close.into_iter().rev() {
            self.ops.push(RegOp::IterEnd(it));
        }
        let at = self.ops.len();
        self.ops.push(RegOp::Jump(0));
        if is_break {
            self.targets[ti].breaks.push(at);
        } else {
            self.targets[ti].continues.push(at);
        }
    }

    fn emit_stmt(&mut self, stmt: &Stmt) {
        self.emit_stmt_labeled(stmt, None);
    }

    fn emit_stmt_labeled(&mut self, stmt: &Stmt, label: Option<Sym>) {
        match stmt {
            Stmt::Line(n) => {
                let pc = self.ops.len() as u32;
                if let Some(last) = self.line_table.last_mut() {
                    if last.0 == pc {
                        last.1 = *n;
                    } else if last.1 != *n {
                        self.line_table.push((pc, *n));
                    }
                } else {
                    self.line_table.push((pc, *n));
                }
            }
            Stmt::Declare(names) => self.declare_block(names, &[]),
            Stmt::Let(name, expr) => {
                let saved = self.next_reg;
                let tmp = self.alloc_reg();
                self.emit_expr(expr, tmp);
                self.next_reg = saved;
                if let Some(slot) = self.lookup_switch_predeclared(name) {
                    match slot {
                        LocalSlot::Reg(r) => {
                            if r != tmp {
                                self.ops.push(RegOp::Move(r, tmp));
                            }
                        }
                        LocalSlot::Cell(c) => {
                            self.ops.push(RegOp::InitCell(c, tmp));
                        }
                    }
                } else {
                    let slot = self.declare_local(name, Life::Ready);
                    match slot {
                        LocalSlot::Reg(r) => {
                            if r != tmp {
                                self.ops.push(RegOp::Move(r, tmp));
                            }
                        }
                        LocalSlot::Cell(c) => {
                            // A cell of its own per declaration, so loop iterations do not share one.
                            self.ops.push(RegOp::NewCell(c, tmp));
                            self.leave_out(1);
                        }
                    }
                }
            }
            Stmt::Init(name, expr) => {
                let saved = self.next_reg;
                match self.binding(name).map(|b| (b.slot, b.life)) {
                    None => self.fail(format!("internal error: unhoisted initialization of `{name}`")),
                    Some((LocalSlot::Reg(r), Life::Unseen)) => {
                        self.emit_expr(expr, r);
                        self.leave_out(1);
                    }
                    Some((slot, life)) => {
                        let tmp = self.alloc_reg();
                        self.emit_expr(expr, tmp);
                        self.ops.push(match slot {
                            LocalSlot::Reg(r) => RegOp::Move(r, tmp),
                            LocalSlot::Cell(c) if life == Life::Unseen => RegOp::NewCell(c, tmp),
                            LocalSlot::Cell(c) => RegOp::InitCell(c, tmp),
                        });
                    }
                }
                self.mark_initialized(name);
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
                let local = match expr {
                    Expr::Assign(t, ..) | Expr::Update(t, ..) => match &**t {
                        Target::Var(name) => self.lookup_local(name),
                        _ => None,
                    },
                    _ => None,
                };
                match (expr, local) {
                    // The value of an assignment or of `i++` is not wanted.
                    (Expr::Assign(t, op, e), local) => {
                        self.emit_assign(t, *op, e, None);
                        if let Some((LocalSlot::Reg(_), _)) = local {
                            self.leave_out(1);
                        }
                    }
                    (Expr::Update(_, delta, _), Some((LocalSlot::Reg(r), false))) => {
                        self.ops.push(RegOp::IncReg(r, r, *delta, true));
                    }
                    _ => {
                        let dst = self.alloc_reg();
                        self.emit_expr(expr, dst);
                    }
                }
                self.next_reg = saved;
            }
            Stmt::Return(expr) => {
                let saved = self.next_reg;
                if self.finallies.is_empty() {
                    let tail_callee = match expr {
                        Expr::Call(name, args)
                            if args.len() == 1
                                && matches!(&args[0], Expr::Spread(s) if matches!(&**s, Expr::Var(v) if self.is_virtual_rest_var(v))) =>
                        {
                            self.lookup_local(name).map(|(slot, tdz)| match (slot, tdz) {
                                (LocalSlot::Reg(r), false) => r,
                                (LocalSlot::Reg(r), true) => {
                                    let sym = self.sym(name);
                                    self.ops.push(RegOp::CheckTdz(r, sym));
                                    r
                                }
                                (LocalSlot::Cell(c), _) => {
                                    let tmp = self.alloc_reg();
                                    let sym = self.sym(name);
                                    self.ops.push(RegOp::LoadCell(tmp, c, sym));
                                    tmp
                                }
                            })
                        }
                        Expr::Apply(callee, args)
                            if args.len() == 1
                                && matches!(&args[0], Expr::Spread(s) if matches!(&**s, Expr::Var(v) if self.is_virtual_rest_var(v)))
                                && !matches!(
                                    &**callee,
                                    Expr::Attr(..) | Expr::Index(..) | Expr::OptAttr(..) | Expr::OptIndex(..)
                                ) =>
                        {
                            Some(self.eval_in_reg(callee, true))
                        }
                        _ => None,
                    };
                    if let Some(r_callee) = tail_callee {
                        self.ops.push(RegOp::TailCallRest(r_callee));
                        self.ops.push(RegOp::Return(r_callee, 0));
                        self.next_reg = saved;
                        return;
                    }
                }
                let dst = self.eval_in_reg(expr, true);
                self.emit_return_val(dst);
                self.next_reg = saved;
            }
            Stmt::Throw(expr) => {
                let saved = self.next_reg;
                let dst = self.alloc_reg();
                self.emit_expr(expr, dst);
                self.ops.push(RegOp::Throw(dst));
                self.next_reg = saved;
            }
            Stmt::Labeled(lbl, inner) => {
                self.emit_stmt_labeled(inner, Some(lbl.clone()));
            }
            Stmt::Block(body) => {
                if let Some(lbl) = label {
                    self.targets.push(BreakTarget {
                        label: Some(lbl),
                        kind: TargetKind::Block,
                        breaks: Vec::new(),
                        continues: Vec::new(),
                        iter_slot: None,
                        finally_depth: self.finallies.len(),
                    });
                    self.emit_block(body);
                    let ctx = self.targets.pop().unwrap();
                    let end_pc = self.ops.len();
                    for brk in ctx.breaks {
                        self.patch_jump(brk, end_pc);
                    }
                } else {
                    self.emit_block(body);
                }
            }
            Stmt::If(arms, els) => {
                let mut ends = Vec::with_capacity(arms.len());
                for (i, (cond, body)) in arms.iter().enumerate() {
                    let skips = self.emit_cond_jump(cond, false);
                    self.emit_block(body);
                    let last = i + 1 == arms.len() && els.is_none();
                    if last || leaves(body) {
                        self.leave_out(1);
                    } else {
                        ends.push(self.ops.len());
                        self.ops.push(RegOp::Jump(0));
                    }
                    let next_pc = self.ops.len();
                    for skip in skips {
                        self.patch_jump(skip, next_pc);
                    }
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
                let start = self.start();
                let exits = self.emit_cond_jump(cond, false);
                self.targets.push(BreakTarget {
                    label,
                    kind: TargetKind::Loop,
                    breaks: Vec::new(),
                    continues: Vec::new(),
                    iter_slot: None,
                    finally_depth: self.finallies.len(),
                });
                self.emit_block(body);
                let ctx = self.targets.pop().unwrap();
                for cont in ctx.continues {
                    self.ops[cont] = self.jump_back(cont, start);
                }
                self.ops.push(self.jump_back(self.ops.len(), start));
                let end_pc = self.ops.len();
                for exit_j in exits {
                    self.patch_jump(exit_j, end_pc);
                }
                for brk in ctx.breaks {
                    self.patch_jump(brk, end_pc);
                }
            }
            Stmt::DoWhile(body, cond) => {
                let start = self.start();
                self.targets.push(BreakTarget {
                    label,
                    kind: TargetKind::Loop,
                    breaks: Vec::new(),
                    continues: Vec::new(),
                    iter_slot: None,
                    finally_depth: self.finallies.len(),
                });
                self.emit_block(body);
                let ctx = self.targets.pop().unwrap();
                let cond_pc = self.ops.len();
                for cont in ctx.continues {
                    self.patch_jump(cont, cond_pc);
                }
                let exits = self.emit_cond_jump(cond, false);
                self.ops.push(self.jump_back(self.ops.len(), start));
                let end_pc = self.ops.len();
                for exit_j in exits {
                    self.patch_jump(exit_j, end_pc);
                }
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
                let start = self.start();
                let exits = self.emit_cond_jump(cond, false);
                self.targets.push(BreakTarget {
                    label,
                    kind: TargetKind::Loop,
                    breaks: Vec::new(),
                    continues: Vec::new(),
                    iter_slot: None,
                    finally_depth: self.finallies.len(),
                });
                self.emit_block(body);
                let ctx = self.targets.pop().unwrap();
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
                self.ops.push(self.jump_back(self.ops.len(), start));
                let end_pc = self.ops.len();
                for exit_j in exits {
                    self.patch_jump(exit_j, end_pc);
                }
                for brk in ctx.breaks {
                    self.patch_jump(brk, end_pc);
                }
                self.scopes.pop();
                self.next_reg = saved_scope_reg;
            }
            Stmt::For(pat, iterable, body) => {
                let saved_scope_reg = self.next_reg;
                // Holds what is iterated over, then each item.
                let val_reg = self.alloc_reg();
                let src = self.eval_or_borrow(iterable, val_reg);
                let iter_slot = self.next_iter;
                if iter_slot >= u16::MAX - 1 {
                    self.fail("RangeError: function exceeds bytecode iterator limit");
                    return;
                }
                self.next_iter += 1;
                self.ops.push(RegOp::IterInit(iter_slot, src));
                self.active_iters.push(iter_slot);
                let start = self.start();
                let next_idx = self.ops.len();
                self.ops.push(RegOp::IterNext(iter_slot, val_reg, 0));
                self.scopes.push(Vec::new());
                self.emit_pattern(pat, val_reg, false);
                let cells = self.scopes.last().unwrap().iter();
                let cells = cells.filter(|b| matches!(b.slot, LocalSlot::Cell(_))).count();
                self.targets.push(BreakTarget {
                    label,
                    kind: TargetKind::Loop,
                    breaks: Vec::new(),
                    continues: Vec::new(),
                    iter_slot: Some(iter_slot),
                    finally_depth: self.finallies.len(),
                });
                self.emit_block(body);
                let ctx = self.targets.pop().unwrap();
                let cont_pc = self.ops.len();
                for cont in ctx.continues {
                    self.patch_jump(cont, cont_pc);
                }
                // The next iteration makes its bindings cells of their own, so closures from this
                // one keep theirs.
                self.leave_out(cells);
                self.ops.push(self.jump_back(self.ops.len(), start));
                let end_pc = self.ops.len();
                self.patch_jump(next_idx, end_pc);
                for brk in ctx.breaks {
                    self.patch_jump(brk, end_pc);
                }
                self.active_iters.pop();
                self.ops.push(RegOp::IterEnd(iter_slot));
                self.scopes.pop();
                self.next_reg = saved_scope_reg;
            }
            Stmt::Switch(disc, arms, default) => {
                let saved_reg = self.next_reg;
                let disc_reg = self.alloc_reg();
                self.emit_expr(disc, disc_reg);
                self.targets.push(BreakTarget {
                    label,
                    kind: TargetKind::Switch,
                    breaks: Vec::new(),
                    continues: Vec::new(),
                    iter_slot: None,
                    finally_depth: self.finallies.len(),
                });
                // One shared lexical scope for the entire switch, matching JS semantics.
                // Pre-declare direct lexical bindings in TDZ before case dispatch so jumping
                // past a `let`/`const` into a later case throws ReferenceError on access while
                // fall-through after initialization observes the written value.
                self.scopes.push(Vec::new());
                let mut switch_names: Vec<Sym> = Vec::new();
                for (_, body) in arms {
                    for s in body {
                        match s {
                            Stmt::Let(n, _) => switch_names.push(n.clone()),
                            Stmt::LetPattern(p, _, false) => p.names(&mut switch_names),
                            Stmt::Declare(ns) => switch_names.extend(ns.iter().cloned()),
                            _ => {}
                        }
                    }
                }
                let mut seen_switch = HashSet::new();
                for n in switch_names {
                    if seen_switch.insert(n.clone()) {
                        let slot = self.declare_switch_local(&n);
                        match slot {
                            LocalSlot::Reg(r) => self.ops.push(RegOp::LoadTdz(r)),
                            LocalSlot::Cell(c) => self.ops.push(RegOp::InitCellTdz(c)),
                        }
                    }
                }
                let mut jumps: Vec<(usize, usize)> = Vec::new();
                for (i, (cases, _)) in arms.iter().enumerate() {
                    for case_expr in cases {
                        let tmp = self.next_reg;
                        let test = match case_expr {
                            Expr::Lit(v @ (Value::Str(_) | Value::Int(_) | Value::Float(_) | Value::Bool(_))) => {
                                self.leave_out(1);
                                RegOp::JumpIfConst(disc_reg, self.add_const(v.clone()), 0)
                            }
                            case_expr => RegOp::JumpIfStrictEq(disc_reg, self.eval_in_reg(case_expr, false), 0),
                        };
                        jumps.push((self.ops.len(), i));
                        self.ops.push(test);
                        self.next_reg = tmp;
                    }
                }
                let fallback = self.ops.len();
                self.ops.push(RegOp::Jump(0));
                let mut starts = Vec::with_capacity(arms.len());
                for (_, body) in arms {
                    starts.push(self.ops.len());
                    self.emit_stmts(body);
                }
                let end_pc = self.ops.len();
                for (at, i) in jumps {
                    self.patch_jump(at, starts[i]);
                }
                self.patch_jump(fallback, default.map_or(end_pc, |i| starts[i]));
                let ctx = self.targets.pop().unwrap();
                for brk in ctx.breaks {
                    self.patch_jump(brk, end_pc);
                }
                self.scopes.pop();
                self.next_reg = saved_reg;
            }
            Stmt::Try(body, catch_name, catch_body, finally_body) => {
                let saved_reg = self.next_reg;
                self.tries += 1;
                let iter_base = self.active_iters.last().map_or(0, |&slot| slot + 1);
                if let Some(fin_stmts) = finally_body {
                    let kind_reg = self.alloc_reg();
                    let val_reg = self.alloc_reg();
                    let text_reg = self.alloc_reg();
                    self.ops.push(RegOp::LoadInt(kind_reg, 0));
                    self.finallies.push(FinallyCtx {
                        kind_reg,
                        val_reg,
                        jumps_to_finally: Vec::new(),
                        exits: Vec::new(),
                        iter_base,
                    });
                    let try_start = self.ops.len() as u32;
                    self.emit_block(body);
                    let try_end = self.ops.len() as u32;
                    let normal_try = self.ops.len();
                    self.ops.push(RegOp::Jump(0));
                    let mut normal_catch = None;
                    let catch_end = if let Some(cb) = catch_body {
                        let catch_pc = self.ops.len() as u32;
                        let catch_saved = self.next_reg;
                        let catch_val = self.alloc_reg();
                        // Inner handler: catches throws from `try` body first.
                        self.handlers.push(TryHandler {
                            start_pc: try_start,
                            end_pc: try_end,
                            handler_pc: catch_pc,
                            val_reg: catch_val,
                            text_reg: 0,
                            kind_reg: 0,
                            is_finally: false,
                            iter_base,
                            frag_base: self.active_frags,
                            elem_base: self.active_elems,
                        });
                        // Reset pending completion to Normal on entering `catch`.
                        self.ops.push(RegOp::LoadInt(kind_reg, 0));
                        self.scopes.push(Vec::new());
                        if let Some(cname) = catch_name {
                            self.bind_reg(cname, catch_val);
                        }
                        self.emit_stmts(cb);
                        self.scopes.pop();
                        self.next_reg = catch_saved;
                        let c_end = self.ops.len() as u32;
                        let j = self.ops.len();
                        self.ops.push(RegOp::Jump(0));
                        normal_catch = Some(j);
                        c_end
                    } else {
                        try_end
                    };
                    let finally_pc = self.ops.len() as u32;
                    // Outer handler: catches throws from `try` (when no catch) or `catch` body.
                    self.handlers.push(TryHandler {
                        start_pc: try_start,
                        end_pc: catch_end,
                        handler_pc: finally_pc,
                        val_reg,
                        text_reg,
                        kind_reg,
                        is_finally: true,
                        iter_base,
                        frag_base: self.active_frags,
                        elem_base: self.active_elems,
                    });
                    let fin = self.finallies.pop().unwrap();
                    self.patch_jump(normal_try, finally_pc as usize);
                    if let Some(j) = normal_catch {
                        self.patch_jump(j, finally_pc as usize);
                    }
                    for j in fin.jumps_to_finally {
                        self.patch_jump(j, finally_pc as usize);
                    }
                    self.emit_block(fin_stmts);
                    // Epilogue: resume pending Return / Throw / Break / Continue if `finally` completed normally.
                    let c_reg = self.alloc_reg();
                    self.ops.push(RegOp::LoadInt(c_reg, 0));
                    let j_normal = self.ops.len();
                    self.ops.push(RegOp::JumpIfStrictEq(kind_reg, c_reg, 0));

                    self.ops.push(RegOp::LoadInt(c_reg, 1));
                    let j_not_ret = self.ops.len();
                    self.ops.push(RegOp::JumpIfStrictNe(kind_reg, c_reg, 0));
                    self.emit_return_val(val_reg);
                    let after_ret = self.ops.len();
                    self.patch_jump(j_not_ret, after_ret);

                    self.ops.push(RegOp::LoadInt(c_reg, 2));
                    let j_not_throw = self.ops.len();
                    self.ops.push(RegOp::JumpIfStrictNe(kind_reg, c_reg, 0));
                    self.ops.push(RegOp::Rethrow(text_reg, val_reg));
                    let after_throw = self.ops.len();
                    self.patch_jump(j_not_throw, after_throw);

                    for (idx, exit) in fin.exits.into_iter().enumerate() {
                        self.ops.push(RegOp::LoadInt(c_reg, 3 + idx as i32));
                        let j_not_exit = self.ops.len();
                        self.ops.push(RegOp::JumpIfStrictNe(kind_reg, c_reg, 0));
                        match exit {
                            PendingExit::Break(lbl) => self.emit_break_or_continue(true, lbl),
                            PendingExit::Continue(lbl) => self.emit_break_or_continue(false, lbl),
                        }
                        let next_pc = self.ops.len();
                        self.patch_jump(j_not_exit, next_pc);
                    }
                    let end_pc = self.ops.len();
                    self.patch_jump(j_normal, end_pc);
                } else if let Some(cb) = catch_body {
                    let try_start = self.ops.len() as u32;
                    self.emit_block(body);
                    let try_end = self.ops.len() as u32;
                    let skip_catch = self.ops.len();
                    self.ops.push(RegOp::Jump(0));
                    let catch_pc = self.ops.len() as u32;
                    let catch_val = self.alloc_reg();
                    self.handlers.push(TryHandler {
                        start_pc: try_start,
                        end_pc: try_end,
                        handler_pc: catch_pc,
                        val_reg: catch_val,
                        text_reg: 0,
                        kind_reg: 0,
                        is_finally: false,
                        iter_base,
                        frag_base: self.active_frags,
                        elem_base: self.active_elems,
                    });
                    self.scopes.push(Vec::new());
                    if let Some(cname) = catch_name {
                        self.bind_reg(cname, catch_val);
                    }
                    self.emit_stmts(cb);
                    self.scopes.pop();
                    let end_pc = self.ops.len();
                    self.patch_jump(skip_catch, end_pc);
                }
                self.tries -= 1;
                self.next_reg = saved_reg;
            }
            Stmt::AssignPattern(targets, expr) => {
                let saved = self.next_reg;
                let src = self.alloc_reg();
                self.emit_expr(expr, src);
                let arr = self.alloc_reg();
                self.ops.push(RegOp::ToArray(arr, src));
                for (i, t) in targets.iter().enumerate() {
                    let item = self.alloc_reg();
                    let idx = self.checked_u16(i, "array destructuring assignment");
                    if self.is_failed() {
                        return;
                    }
                    self.ops.push(RegOp::GetIndexConst(item, arr, idx));
                    self.emit_target_write_reg(t, item);
                    self.next_reg = arr + 1;
                }
                self.next_reg = saved;
            }
            Stmt::Break(lbl) => self.emit_break_or_continue(true, lbl.clone()),
            Stmt::Continue(lbl) => self.emit_break_or_continue(false, lbl.clone()),
        }
    }

    fn emit_pattern(&mut self, pat: &Pattern, val: u16, init: bool) {
        match pat {
            Pattern::Name(name) => {
                let (slot, life) = if init {
                    match self.mark_initialized(name) {
                        Some(found) => found,
                        None => {
                            self.fail(format!("internal error: unhoisted pattern binding `{name}`"));
                            return;
                        }
                    }
                } else if let Some(s) = self.lookup_switch_predeclared(name) {
                    (s, Life::Checked)
                } else {
                    self.bind_reg(name, val);
                    return;
                };
                self.ops.push(match slot {
                    LocalSlot::Reg(r) => RegOp::Move(r, val),
                    LocalSlot::Cell(c) if life == Life::Unseen => RegOp::NewCell(c, val),
                    LocalSlot::Cell(c) => RegOp::InitCell(c, val),
                });
            }
            Pattern::Array(items, rest) => {
                let list = self.alloc_reg();
                self.ops.push(RegOp::ToArray(list, val));
                for (i, item) in items.iter().enumerate() {
                    if let Some((p, default)) = item {
                        let i = self.checked_u16(i, "array destructuring");
                        if self.is_failed() {
                            return;
                        }
                        let v = self.pattern_reg(p, init);
                        self.ops.push(RegOp::GetIndexConst(v, list, i));
                        self.leave_out(1);
                        self.emit_item(p, default.as_ref(), v, init);
                    }
                }
                if let Some(rest) = rest {
                    let v = self.alloc_reg();
                    let start = self.checked_u16(items.len(), "array rest destructuring");
                    if self.is_failed() {
                        return;
                    }
                    self.ops.push(RegOp::SliceFrom(v, list, start));
                    self.emit_pattern(rest, v, init);
                }
            }
            Pattern::Object(items, rest) => {
                self.ops.push(RegOp::RequireObj(val));
                let keys_base = self.alloc_regs(items.len());
                if self.is_failed() {
                    return;
                }
                for (idx, (k_expr, p, default)) in items.iter().enumerate() {
                    let k_reg = keys_base + idx as u16;
                    self.emit_expr(k_expr, k_reg);
                    if matches!(k_expr, Expr::Lit(Value::Str(_))) {
                        self.leave_out(1);
                    } else {
                        self.ops.push(RegOp::ToString(k_reg, k_reg));
                    }
                    let v = self.pattern_reg(p, init);
                    self.ops.push(RegOp::GetIndex(v, val, k_reg));
                    self.emit_item(p, default.as_ref(), v, init);
                }
                if let Some(rest_name) = rest {
                    let v = self.alloc_reg();
                    let n_keys = self.checked_u16(items.len(), "object rest destructuring");
                    if self.is_failed() {
                        return;
                    }
                    self.ops.push(RegOp::ObjectRest(v, val, keys_base, n_keys));
                    self.emit_pattern(&Pattern::Name(rest_name.clone()), v, init);
                }
            }
        }
    }

    /// The register for the part of a value that the pattern `p` takes: that of the hoisted local
    /// it initializes, if the pattern is one that nothing has mentioned yet, or a new one.
    fn pattern_reg(&mut self, p: &Pattern, init: bool) -> u16 {
        if init
            && let Pattern::Name(name) = p
            && let Some(b) = self.binding(name)
            && let (LocalSlot::Reg(r), Life::Unseen) = (b.slot, b.life)
        {
            return r;
        }
        self.alloc_reg()
    }

    /// Take the part of a value in `v`, a `pattern_reg` of `p`, apart: its default if it is
    /// undefined, then the pattern.
    fn emit_item(&mut self, p: &Pattern, default: Option<&Expr>, v: u16, init: bool) {
        if let Some(d) = default {
            let skip = self.ops.len();
            self.ops.push(RegOp::JumpIfNotUndef(v, 0));
            self.emit_expr(d, v);
            let end = self.ops.len();
            self.patch_jump(skip, end);
        }
        if init
            && let Pattern::Name(name) = p
            && let Some((LocalSlot::Reg(r), false)) = self.lookup_local(name)
            && r == v
        {
            self.mark_initialized(name);
            self.leave_out(1);
        } else {
            self.emit_pattern(p, v, init);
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
                            self.emit_into_local(name, r, expr);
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
                            if !assigns(expr, name) {
                                if !self.is_pure_arg(expr) {
                                    self.leave_out(2);
                                }
                                let rhs = self.eval_in_reg(expr, true);
                                self.emit_bin(r, bop, r, rhs);
                            } else {
                                let old = self.alloc_reg();
                                self.ops.push(RegOp::Move(old, r));
                                let rhs = self.alloc_reg();
                                self.emit_expr(expr, rhs);
                                let res = self.alloc_reg();
                                self.emit_bin(res, bop, old, rhs);
                                self.ops.push(RegOp::Move(r, res));
                            }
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
                            self.emit_into_local(name, r, expr);
                            if matches!(expr, Expr::Lit(_)) {
                                self.leave_out(1);
                            }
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
                            let ic = self.alloc_ic();
                            self.ops.push(RegOp::LoadGlobal(cur, sym, ic));
                            let rhs = self.alloc_reg();
                            self.emit_expr(expr, rhs);
                            let res = out.unwrap_or(cur);
                            self.emit_bin(res, bop, cur, rhs);
                            self.ops.push(RegOp::StoreGlobal(sym, res));
                        }
                        AssignOp::And | AssignOp::Or | AssignOp::Nullish => {
                            let cur = out.unwrap_or_else(|| self.alloc_reg());
                            let ic = self.alloc_ic();
                            self.ops.push(RegOp::LoadGlobal(cur, sym, ic));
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
            Target::Private(base, field) => {
                let obj = self.alloc_reg();
                self.emit_target_read(base, obj);
                let sym = self.sym(field);
                let val = out.unwrap_or_else(|| self.alloc_reg());
                match op {
                    AssignOp::Set => {
                        self.emit_expr(expr, val);
                        self.ops.push(RegOp::SetPrivate(obj, sym, val));
                    }
                    AssignOp::Bin(bop) => {
                        let cur = self.alloc_reg();
                        self.ops.push(RegOp::GetPrivate(cur, obj, sym));
                        let rhs = self.alloc_reg();
                        self.emit_expr(expr, rhs);
                        self.emit_bin(val, bop, cur, rhs);
                        self.ops.push(RegOp::SetPrivate(obj, sym, val));
                    }
                    AssignOp::And | AssignOp::Or | AssignOp::Nullish => {
                        self.ops.push(RegOp::GetPrivate(val, obj, sym));
                        let skip = self.ops.len();
                        self.ops.push(match op {
                            AssignOp::And => RegOp::JumpIfFalsy(val, 0),
                            AssignOp::Or => RegOp::JumpIfTruthy(val, 0),
                            _ => RegOp::JumpIfPresent(val, 0),
                        });
                        self.emit_expr(expr, val);
                        self.ops.push(RegOp::SetPrivate(obj, sym, val));
                        let end = self.ops.len();
                        self.patch_jump(skip, end);
                    }
                }
            }
            Target::Expr(_) => self.fail("SyntaxError: invalid left-hand side in assignment"),
        }
    }

    /// Give the local `name`, in register `r`, the value of `expr`.
    fn emit_into_local(&mut self, name: &Sym, r: u16, expr: &Expr) {
        if self.can_target(name, expr) {
            self.emit_expr(expr, r);
            if !matches!(expr, Expr::Lit(_)) {
                self.leave_out(1);
            }
        } else {
            let tmp = self.alloc_reg();
            self.emit_expr(expr, tmp);
            self.ops.push(RegOp::Move(r, tmp));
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
            Target::Private(base, field) => {
                let saved = self.next_reg;
                let obj = self.alloc_reg();
                self.emit_target_read(base, obj);
                let sym = self.sym(field);
                self.ops.push(RegOp::GetPrivate(dst, obj, sym));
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
        }
    }

    fn emit_var(&mut self, name: &Sym, dst: u16) {
        if self.is_virtual_rest_var(name) {
            self.ops.push(RegOp::RestToList(dst));
            return;
        }
        if let Some((slot, tdz)) = self.lookup_local(name) {
            match slot {
                LocalSlot::Reg(r) => {
                    if tdz {
                        let sym = self.sym(name);
                        self.ops.push(RegOp::CheckTdz(r, sym));
                    }
                    if dst != r {
                        self.ops.push(RegOp::Move(dst, r));
                    } else {
                        self.leave_out(1);
                    }
                }
                LocalSlot::Cell(c) => {
                    let sym = self.sym(name);
                    self.ops.push(RegOp::LoadCell(dst, c, sym));
                }
            }
        } else {
            let sym = self.sym(name);
            let ic = self.alloc_ic();
            self.ops.push(RegOp::LoadGlobal(dst, sym, ic));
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
        let base = self.alloc_regs(args.len());
        if self.is_failed() {
            return (0, 0, None);
        }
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
                    // Only snapshot eagerly when a later argument could mutate `inner` or throw
                    // before iteration (literals and plain non-TDZ locals are side-effect-free).
                    let need_snap = args[i + 1..].iter().any(|later| {
                        let e = match later {
                            Expr::Spread(x) => x,
                            other => other,
                        };
                        match e {
                            Expr::Lit(_) => false,
                            Expr::Var(_) => self.plain_local_reg(e).is_none(),
                            _ => true,
                        }
                    });
                    if need_snap {
                        self.ops.push(RegOp::SpreadSnap(r, r));
                    }
                } else {
                    flags.push(false);
                    self.emit_expr(a, r);
                }
            }
            let plan_idx = self.checked_u16(self.spreads.len(), "spread plans");
            if self.is_failed() {
                return (0, 0, None);
            }
            self.spreads.push(SpreadPlan { start: base, flags });
            (base, args.len() as u16, Some(plan_idx))
        }
    }

    /// `obj.method(args)` whose arguments can change what `obj.method` is: it is looked up before
    /// they are evaluated.
    fn emit_prepared_call(&mut self, dst: u16, obj: u16, method: &Sym, args: &[Expr]) {
        let sym = self.sym(method);
        let callee = self.alloc_reg();
        let is_spread = args.iter().any(|a| matches!(a, Expr::Spread(_)));
        self.ops.push(if is_spread {
            RegOp::GetAttr(callee, obj, sym)
        } else {
            RegOp::PrepMethod(callee, obj, sym)
        });
        let (arg_base, len, spread) = self.emit_args(args);
        self.ops.push(match spread {
            Some(plan) => RegOp::CallWithRecvSpread(dst, callee, obj, plan),
            None if len == 1 && &**method == "push" => RegOp::Push(dst, callee, obj, sym, arg_base),
            None => RegOp::CallPrepared(dst, callee, obj, sym, arg_base, len),
        });
    }

    fn emit_expr(&mut self, expr: &Expr, dst: u16) {
        if self.is_failed() {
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
                    let total = entries.len().saturating_mul(2);
                    let base = self.alloc_regs(total);
                    if self.is_failed() {
                        return;
                    }
                    for (i, (k, v)) in entries.iter().enumerate() {
                        let kr = base + (i * 2) as u16;
                        self.emit_expr(k, kr);
                        if !matches!(k, Expr::Lit(Value::Str(_))) {
                            self.ops.push(RegOp::ToString(kr, kr));
                        }
                        self.emit_expr(v, kr + 1);
                    }
                    self.ops.push(RegOp::MakeMap(dst, base, entries.len() as u16));
                } else {
                    let total_regs: usize = entries
                        .iter()
                        .map(|(k, _)| if matches!(k, Expr::Spread(_)) { 1 } else { 2 })
                        .sum();
                    let base = self.alloc_regs(total_regs);
                    if self.is_failed() {
                        return;
                    }
                    let mut is_spread = Vec::with_capacity(entries.len());
                    let mut r = base;
                    for (idx, (k, v)) in entries.iter().enumerate() {
                        if let Expr::Spread(inner) = k {
                            is_spread.push(true);
                            self.emit_expr(inner, r);
                            let later_impure = entries[idx + 1..].iter().any(|(lk, lv)| {
                                if let Expr::Spread(x) = lk {
                                    !self.is_pure_arg(x)
                                } else {
                                    !self.is_pure_arg(lk) || !self.is_pure_arg(lv)
                                }
                            });
                            if later_impure {
                                self.ops.push(RegOp::MapSpreadSnap(r, r));
                            }
                            r += 1;
                        } else {
                            is_spread.push(false);
                            self.emit_expr(k, r);
                            if !matches!(k, Expr::Lit(Value::Str(_))) {
                                self.ops.push(RegOp::ToString(r, r));
                            }
                            self.emit_expr(v, r + 1);
                            r += 2;
                        }
                    }
                    let plan_idx = self.checked_u16(self.map_spreads.len(), "object spread plans");
                    if self.is_failed() {
                        return;
                    }
                    self.map_spreads.push(MapSpreadPlan { start: base, is_spread });
                    self.ops.push(RegOp::MakeMapSpread(dst, plan_idx));
                }
                self.next_reg = saved;
            }
            Expr::Attr(base, field) => {
                if matches!(&**base, Expr::Var(v) if &**v == "super") {
                    let sym = self.sym(field);
                    self.ops.push(RegOp::SuperGet(dst, sym));
                    return;
                }
                if let Expr::Var(n) = &**base
                    && self.is_virtual_rest_var(n)
                    && &**field == "length"
                {
                    self.ops.push(RegOp::RestLen(dst));
                    return;
                }
                if let Expr::Var(mod_name) = &**base
                    && &**mod_name != "tok"
                    && self.lookup_local(mod_name).is_none()
                    && !self.is_virtual_rest_var(mod_name)
                {
                    let saved = self.next_reg;
                    let recv = self.alloc_reg();
                    let mod_sym = self.sym(mod_name);
                    let field_sym = self.sym(field);
                    let ic = self.alloc_ic();
                    self.ops.push(RegOp::LoadModProp(dst, recv, mod_sym, field_sym, ic));
                    self.next_reg = saved;
                    return;
                }
                let saved = self.next_reg;
                let obj = self.eval_in_reg(base, true);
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
            Expr::Private(base, field) => {
                let saved = self.next_reg;
                let obj = self.eval_in_reg(base, true);
                let sym = self.sym(field);
                self.ops.push(RegOp::GetPrivate(dst, obj, sym));
                self.next_reg = saved;
            }
            Expr::PrivateMethod(base, field, args) => {
                let saved = self.next_reg;
                let obj = self.alloc_reg();
                self.emit_expr(base, obj);
                let sym = self.sym(field);
                let (arg_base, len, spread) = self.emit_args(args);
                if let Some(plan) = spread {
                    self.ops.push(RegOp::CallPrivateMethodSpread(dst, obj, sym, plan));
                } else {
                    self.ops.push(RegOp::CallPrivateMethod(dst, obj, sym, arg_base, len));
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
                    self.fail("SyntaxError: optional property access outside optional chain");
                    return;
                }
                let sym = self.sym(field);
                self.ops.push(RegOp::GetAttr(dst, obj, sym));
                self.next_reg = saved;
            }
            Expr::Index(base, idx) => {
                let saved = self.next_reg;
                if let Expr::Var(n) = &**base
                    && self.is_virtual_rest_var(n)
                {
                    if let Expr::Lit(Value::Int(k)) = &**idx
                        && *k >= 0
                        && *k <= u16::MAX as i64
                    {
                        self.ops.push(RegOp::RestGetConst(dst, *k as u16));
                    } else {
                        let kr = self.eval_in_reg(idx, true);
                        self.ops.push(RegOp::RestGet(dst, kr));
                    }
                    self.next_reg = saved;
                    return;
                }
                if let Expr::Lit(Value::Int(k)) = &**idx
                    && *k >= 0
                    && *k <= u16::MAX as i64
                {
                    let obj = self.eval_in_reg(base, true);
                    self.ops.push(RegOp::GetIndexConst(dst, obj, *k as u16));
                    self.next_reg = saved;
                    return;
                }
                let obj = self.eval_left(base, idx);
                let key = self.eval_in_reg(idx, true);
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
                    self.fail("SyntaxError: optional index access outside optional chain");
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
                let r = self.eval_or_borrow(x, dst);
                self.ops.push(RegOp::Neg(dst, r));
            }
            Expr::Not(x) => {
                let r = if let Expr::Truthy(x) = &**x {
                    self.leave_out(1);
                    self.eval_or_borrow(x, dst)
                } else {
                    self.eval_or_borrow(x, dst)
                };
                self.ops.push(RegOp::Not(dst, r));
            }
            Expr::Truthy(x) => {
                let r = self.eval_or_borrow(x, dst);
                self.ops.push(RegOp::Truthy(dst, r));
            }
            Expr::ToString(x) => {
                let r = self.eval_or_borrow(x, dst);
                self.ops.push(RegOp::ToString(dst, r));
            }
            Expr::Keys(x) => {
                let r = self.eval_or_borrow(x, dst);
                self.ops.push(RegOp::Keys(dst, r));
            }
            Expr::Unary(op, x) => {
                let r = self.eval_or_borrow(x, dst);
                self.ops.push(RegOp::Unary(dst, *op, r));
            }
            Expr::Typeof(x) => {
                if let Expr::Var(n) = &**x
                    && self.lookup_local(n).is_none()
                {
                    let sym = self.sym(n);
                    self.ops.push(RegOp::TypeOfGlobal(dst, sym));
                } else {
                    let r = self.eval_or_borrow(x, dst);
                    self.ops.push(RegOp::TypeOf(dst, r));
                }
            }
            Expr::Bin(op, a, b) => {
                if let Some((text, instructions)) = joined_text(expr, JOINED) {
                    self.leave_out(instructions - 1);
                    let c = self.add_const(text);
                    self.ops.push(RegOp::LoadConst(dst, c));
                    return;
                }
                let saved = self.next_reg;
                if let Some((x, ty, eq)) = self.match_typeof_cmp(*op, a, b) {
                    let rx = self.eval_in_reg(x, true);
                    self.ops.push(RegOp::IsType(dst, rx, ty));
                    if !eq {
                        self.ops.push(RegOp::Not(dst, dst));
                    }
                    self.next_reg = saved;
                    return;
                }
                // The sum so far of `a + b + c` is in `dst`, where the next text can be added to it
                // (`Interp::append`). A local keeps what it has until the whole sum is there.
                let ra = match self.held_local(a, std::iter::once(&**b)) {
                    None if !self.is_local(dst) => {
                        self.emit_expr(a, dst);
                        dst
                    }
                    _ => self.eval_left(a, b),
                };
                let rb = self.eval_in_reg(b, true);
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
                let els_jumps = self.emit_cond_jump(c, false);
                self.emit_expr(a, dst);
                let end_j = self.ops.len();
                self.ops.push(RegOp::Jump(0));
                let els_pc = self.ops.len();
                for els in els_jumps {
                    self.patch_jump(els, els_pc);
                }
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
                if &**name == "super" {
                    let (base, len, spread) = self.emit_args(args);
                    if let Some(plan) = spread {
                        self.ops.push(RegOp::SuperCallSpread(dst, plan));
                    } else {
                        self.ops.push(RegOp::SuperCall(dst, base, len));
                    }
                    self.next_reg = saved;
                    return;
                }
                if let Some((slot, tdz)) = self.lookup_local(name) {
                    if args.len() == 1
                        && let Expr::Spread(inner) = &args[0]
                        && let Expr::Var(r) = &**inner
                        && self.is_virtual_rest_var(r)
                    {
                        let callee = match (slot, tdz) {
                            (LocalSlot::Reg(r), false) => r,
                            (LocalSlot::Reg(r), true) => {
                                let sym = self.sym(name);
                                self.ops.push(RegOp::CheckTdz(r, sym));
                                r
                            }
                            (LocalSlot::Cell(c), _) => {
                                let tmp = self.alloc_reg();
                                let sym = self.sym(name);
                                self.ops.push(RegOp::LoadCell(tmp, c, sym));
                                tmp
                            }
                        };
                        self.ops.push(RegOp::CallRest(dst, callee));
                        self.next_reg = saved;
                        return;
                    }
                    let callee = match slot {
                        LocalSlot::Reg(r) => {
                            if tdz {
                                let sym = self.sym(name);
                                self.ops.push(RegOp::CheckTdz(r, sym));
                            }
                            if args.iter().any(|a| assigns(a, name)) {
                                let callee = self.alloc_reg();
                                self.ops.push(RegOp::Move(callee, r));
                                callee
                            } else {
                                self.leave_out(1);
                                r
                            }
                        }
                        LocalSlot::Cell(c) => {
                            let callee = self.alloc_reg();
                            let sym = self.sym(name);
                            self.ops.push(RegOp::LoadCell(callee, c, sym));
                            callee
                        }
                    };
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
                        let ic = self.alloc_ic();
                        self.ops.push(RegOp::CallGlobal(dst, sym, base, len, ic));
                    }
                }
                self.next_reg = saved;
            }
            Expr::Apply(callee, args) => {
                // Inline 1-param IIFE `((v) => body)(arg)` — emitted for every Jinja `and`/`or`.
                if let Some((param, body)) = inlineable_iife(callee, args) {
                    let saved = self.next_reg;
                    // An argument that is a local can be the parameter, if neither gets another
                    // value while the body runs and the body's value goes somewhere else.
                    let held = self.held_local(&args[0], std::iter::once(body));
                    let arg_reg = match held.filter(|&r| r != dst && !assigns(body, param)) {
                        Some(r) => {
                            self.leave_out(1);
                            r
                        }
                        None => self.eval_in_reg(&args[0], false),
                    };
                    self.scopes.push(Vec::new());
                    if self.captured_names.contains(param) {
                        if let LocalSlot::Cell(c) = self.declare_local(param, Life::Ready) {
                            self.ops.push(RegOp::NewCell(c, arg_reg));
                        }
                    } else {
                        self.bind_reg(param, arg_reg);
                    }
                    self.emit_expr(body, dst);
                    self.scopes.pop();
                    self.next_reg = saved;
                    return;
                }
                let saved = self.next_reg;
                if args.len() == 1
                    && let Expr::Spread(inner) = &args[0]
                    && let Expr::Var(r) = &**inner
                    && self.is_virtual_rest_var(r)
                    && !matches!(
                        &**callee,
                        Expr::Attr(..) | Expr::Index(..) | Expr::OptAttr(..) | Expr::OptIndex(..)
                    )
                {
                    let cf = self.eval_in_reg(callee, true);
                    self.ops.push(RegOp::CallRest(dst, cf));
                    self.next_reg = saved;
                    return;
                }
                let cf = self.alloc_reg();
                let recv = self.emit_callee_with_recv(callee, cf);
                let (base, len, spread) = self.emit_args(args);
                match (recv, spread) {
                    (Some(r), Some(plan)) => self.ops.push(RegOp::CallWithRecvSpread(dst, cf, r, plan)),
                    (Some(r), None) => self.ops.push(RegOp::CallWithRecv(dst, cf, r, base, len)),
                    (None, Some(plan)) => self.ops.push(RegOp::CallSpread(dst, cf, plan)),
                    (None, None) => self.ops.push(RegOp::Call(dst, cf, base, len)),
                }
                self.next_reg = saved;
            }
            Expr::OptApply(callee, args) => {
                let saved = self.next_reg;
                let cf = self.alloc_reg();
                let recv = self.emit_callee_with_recv(callee, cf);
                let check = self.ops.len();
                self.ops.push(RegOp::OptCheck(cf, 0));
                if let Some(c) = self.opt_chains.last_mut() {
                    c.push(check);
                } else {
                    self.fail("SyntaxError: optional call outside optional chain");
                    return;
                }
                let (base, len, spread) = self.emit_args(args);
                let at = self.ops.len();
                match (recv, spread) {
                    (Some(r), Some(plan)) => self.ops.push(RegOp::OptCallWithRecvSpread(dst, cf, r, plan, 0)),
                    (Some(r), None) => self.ops.push(RegOp::OptCallWithRecv(dst, cf, r, base, len, 0)),
                    (None, Some(plan)) => self.ops.push(RegOp::OptCallSpread(dst, cf, plan, 0)),
                    (None, None) => self.ops.push(RegOp::OptCall(dst, cf, base, len, 0)),
                }
                if let Some(c) = self.opt_chains.last_mut() {
                    c.push(at);
                } else {
                    self.fail("SyntaxError: optional call outside optional chain");
                }
                self.next_reg = saved;
            }
            Expr::Method(base, method, args) => {
                let saved = self.next_reg;
                let sym = self.sym(method);
                if matches!(base.as_ref(), Expr::Var(v) if &**v == "super") {
                    let (arg_base, len, spread) = self.emit_args(args);
                    if let Some(plan) = spread {
                        self.ops.push(RegOp::SuperMethodSpread(dst, sym, plan));
                    } else {
                        self.ops.push(RegOp::SuperMethod(dst, sym, arg_base, len));
                    }
                    self.next_reg = saved;
                    return;
                }
                if matches!(base.as_ref(), Expr::Var(v) if &**v == "harness")
                    && self.lookup_local(&Rc::from("harness")).is_none()
                {
                    let (arg_base, len, spread) = self.emit_args(args);
                    if let Some(plan) = spread {
                        self.ops.push(RegOp::CallHarnessSpread(dst, sym, plan));
                    } else {
                        self.ops.push(RegOp::CallHarness(dst, sym, arg_base, len));
                    }
                    self.next_reg = saved;
                    return;
                }
                if let Expr::Attr(h, ns) = base.as_ref()
                    && matches!(&**ns, "store" | "machine" | "signal")
                    && matches!(h.as_ref(), Expr::Var(v) if &**v == "harness")
                    && self.lookup_local(&Rc::from("harness")).is_none()
                {
                    let full: Sym = Rc::from(format!("{ns}.{method}"));
                    let full_sym = self.sym(&full);
                    let (arg_base, len, spread) = self.emit_args(args);
                    if let Some(plan) = spread {
                        self.ops.push(RegOp::CallHarnessSpread(dst, full_sym, plan));
                    } else {
                        self.ops.push(RegOp::CallHarness(dst, full_sym, arg_base, len));
                    }
                    self.next_reg = saved;
                    return;
                }
                if &**method == "fill"
                    && let Expr::Call(ctor_name, count) | Expr::New(ctor_name, count) = base.as_ref()
                    && &**ctor_name == "Array"
                    && self.lookup_local(ctor_name).is_none()
                    && count.len() == 1
                    && !matches!(&count[0], Expr::Spread(_))
                {
                    let is_new = matches!(base.as_ref(), Expr::New(..));
                    let ctor = self.alloc_reg();
                    self.emit_var(ctor_name, ctor);
                    let cnt = self.alloc_reg();
                    self.emit_expr(&count[0], cnt);
                    let (arg_base, len, spread) = self.emit_args(args);
                    if let Some(plan) = spread {
                        self.ops.push(RegOp::ArrayFillSpread(dst, ctor, cnt, plan, is_new));
                    } else {
                        self.ops.push(RegOp::ArrayFill(dst, ctor, cnt, arg_base, len, is_new));
                    }
                    self.next_reg = saved;
                    return;
                }
                // Fused `J.call(J.attr(obj, "get"), key [, def])` -> single register op (zero `Bound` alloc).
                if &**method == "call"
                    && let Expr::Var(mod_name) = base.as_ref()
                    && self.lookup_local(mod_name).is_none()
                    && !self.is_virtual_rest_var(mod_name)
                    && (args.len() == 2 || args.len() == 3)
                    && !args.iter().any(|a| matches!(a, Expr::Spread(_)))
                    && let Expr::Method(a_base, a_method, a_args) = &args[0]
                    && &**a_method == "attr"
                    && matches!(a_base.as_ref(), Expr::Var(v) if v == mod_name)
                    && a_args.len() == 2
                    && !matches!(&a_args[0], Expr::Spread(_))
                    && matches!(&a_args[1], Expr::Lit(Value::Str(s)) if &**s == "get")
                {
                    let mod_sym = self.sym(mod_name);
                    let obj_r = self.alloc_reg();
                    self.emit_expr(&a_args[0], obj_r);
                    let key_r = self.alloc_reg();
                    self.emit_expr(&args[1], key_r);
                    let def_r = if args.len() == 3 {
                        let r = self.alloc_reg();
                        self.emit_expr(&args[2], r);
                        r
                    } else {
                        u16::MAX
                    };
                    let ic = self.alloc_ic();
                    self.ops
                        .push(RegOp::JinjaDictGet(dst, mod_sym, obj_r, key_r, def_r, ic));
                    self.next_reg = saved;
                    return;
                }
                // Fused `J.setattr(ns, "k", J.add([J.slice(]J.attr(ns, "k")[..)], rhs))` -> O(1) in-place append.
                if &**method == "setattr"
                    && let Expr::Var(mod_name) = base.as_ref()
                    && self.lookup_local(mod_name).is_none()
                    && !self.is_virtual_rest_var(mod_name)
                    && args.len() == 3
                    && !args.iter().any(|a| matches!(a, Expr::Spread(_)))
                    && let Expr::Var(ns_var) = &args[0]
                    && let Expr::Lit(Value::Str(field_name)) = &args[1]
                    && let Expr::Method(add_base, add_m, add_args) = &args[2]
                    && &**add_m == "add"
                    && matches!(add_base.as_ref(), Expr::Var(v) if v == mod_name)
                    && add_args.len() == 2
                    && !add_args.iter().any(|a| matches!(a, Expr::Spread(_)))
                {
                    let field_rc = field_name.to_rc();
                    let is_same_attr = |e: &Expr| -> bool {
                        matches!(
                            e,
                            Expr::Method(b, m, aa)
                                if &**m == "attr"
                                    && matches!(b.as_ref(), Expr::Var(v) if v == mod_name)
                                    && aa.len() == 2
                                    && matches!(&aa[0], Expr::Var(v) if v == ns_var)
                                    && matches!(&aa[1], Expr::Lit(Value::Str(s)) if **s == *field_rc)
                        )
                    };
                    let is_undef = |e: &Expr| -> bool {
                        matches!(e, Expr::Lit(Value::Undef))
                            || matches!(e, Expr::Var(v) if &**v == "undefined" && self.lookup_local(v).is_none())
                    };
                    let replace_last = if is_same_attr(&add_args[0]) {
                        Some(0u8)
                    } else if let Expr::Method(sb, sm, sa) = &add_args[0]
                        && &**sm == "slice"
                        && matches!(sb.as_ref(), Expr::Var(v) if v == mod_name)
                        && sa.len() == 4
                        && is_same_attr(&sa[0])
                        && is_undef(&sa[1])
                        && is_undef(&sa[3])
                        && matches!(
                            &sa[2],
                            Expr::Method(nb, nm, na)
                                if &**nm == "neg"
                                    && matches!(nb.as_ref(), Expr::Var(v) if v == mod_name)
                                    && na.len() == 1
                                    && matches!(&na[0], Expr::Lit(Value::Int(1)))
                        )
                    {
                        Some(1u8)
                    } else {
                        None
                    };
                    if let Some(rl) = replace_last {
                        let mod_sym = self.sym(mod_name);
                        let key_sym = self.sym(&field_rc);
                        let ns_r = self.alloc_reg();
                        self.emit_expr(&args[0], ns_r);
                        let rhs_r = self.alloc_reg();
                        self.emit_expr(&add_args[1], rhs_r);
                        self.ops
                            .push(RegOp::JinjaNsAppend(dst, mod_sym, ns_r, key_sym, rhs_r, rl));
                        self.next_reg = saved;
                        return;
                    }
                }
                let pure = args.iter().all(|a| self.is_pure_arg(a));
                // Non-local `M.prop(args...)` (such as `J.attr(...)`, `Array.isArray(...)`,
                // `Object.keys(...)`): resolve `(M, M.prop)` via `mod_prop_cache`.
                if (&**method != "call" || matches!(base.as_ref(), Expr::Var(v) if &**v == "J"))
                    && let Expr::Var(mod_name) = base.as_ref()
                    && self.lookup_local(mod_name).is_none()
                    && !self.is_virtual_rest_var(mod_name)
                {
                    let mod_sym = self.sym(mod_name);
                    if pure {
                        let (arg_base, len, spread) = self.emit_args(args);
                        if let Some(plan) = spread {
                            let obj = self.alloc_reg();
                            let callee = self.alloc_reg();
                            let ic = self.alloc_ic();
                            self.ops.push(RegOp::LoadModProp(callee, obj, mod_sym, sym, ic));
                            self.ops.push(RegOp::CallWithRecvSpread(dst, callee, obj, plan));
                        } else {
                            let ic = self.alloc_ic();
                            self.ops
                                .push(RegOp::CallModMethod(dst, mod_sym, sym, arg_base, len, ic));
                        }
                    } else {
                        let has_spread = args.iter().any(|a| matches!(a, Expr::Spread(_)));
                        let has_await = args.iter().any(expr_has_await);
                        let obj = self.alloc_reg();
                        let callee = self.alloc_reg();
                        let ic = self.alloc_ic();
                        if has_spread || has_await {
                            self.ops.push(RegOp::LoadModProp(callee, obj, mod_sym, sym, ic));
                            let (arg_base, len, spread) = self.emit_args(args);
                            if let Some(plan) = spread {
                                self.ops.push(RegOp::CallWithRecvSpread(dst, callee, obj, plan));
                            } else {
                                self.ops.push(RegOp::CallWithRecv(dst, callee, obj, arg_base, len));
                            }
                        } else {
                            self.ops.push(RegOp::PrepModMethod(callee, obj, mod_sym, sym, ic));
                            let (arg_base, len, _) = self.emit_args(args);
                            self.ops.push(RegOp::CallModProp(dst, callee, obj, arg_base, len, ic));
                        }
                    }
                    self.next_reg = saved;
                    return;
                }
                let obj = match self.held_local(base, args.iter()) {
                    Some(r) => {
                        self.leave_out(1);
                        r
                    }
                    None => self.eval_in_reg(base, false),
                };
                if pure || &**method == "call" {
                    let (arg_base, len, spread) = self.emit_args(args);
                    self.ops.push(match spread {
                        Some(plan) => RegOp::CallMethodSpread(dst, obj, sym, plan),
                        None if len == 1 && &**method == "push" => RegOp::Push(dst, u16::MAX, obj, sym, arg_base),
                        None => RegOp::CallMethod(dst, obj, sym, arg_base, len),
                    });
                } else {
                    self.emit_prepared_call(dst, obj, method, args);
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
                    self.fail("SyntaxError: optional call outside optional chain");
                    return;
                }
                self.emit_prepared_call(dst, obj, method, args);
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
                let saved = self.next_reg;
                match &**t {
                    Target::Var(name) => {
                        if let Some((LocalSlot::Reg(r), tdz)) = self.lookup_local(name) {
                            if tdz {
                                let sym = self.sym(name);
                                self.ops.push(RegOp::CheckTdz(r, sym));
                            }
                            self.ops.push(RegOp::IncReg(dst, r, *delta, *prefix));
                            return;
                        }
                        let cur = self.alloc_reg();
                        self.emit_var(name, cur);
                        let num = self.alloc_reg();
                        self.ops.push(RegOp::Unary(num, UnaryOp::Plus, cur));
                        let one = self.alloc_reg();
                        self.ops.push(RegOp::LoadInt(one, *delta as i32));
                        let next = self.alloc_reg();
                        self.ops.push(RegOp::Add(next, num, one));
                        let sym = self.sym(name);
                        if let Some((LocalSlot::Cell(c), _)) = self.lookup_local(name) {
                            self.ops.push(RegOp::StoreCell(c, next, sym));
                        } else {
                            self.ops.push(RegOp::StoreGlobal(sym, next));
                        }
                        self.ops.push(RegOp::Move(dst, if *prefix { next } else { num }));
                    }
                    Target::Attr(base, field) => {
                        let obj = self.alloc_reg();
                        self.emit_target_read(base, obj);
                        let sym = self.sym(field);
                        let cur = self.alloc_reg();
                        self.ops.push(RegOp::GetAttr(cur, obj, sym));
                        let num = self.alloc_reg();
                        self.ops.push(RegOp::Unary(num, UnaryOp::Plus, cur));
                        let one = self.alloc_reg();
                        self.ops.push(RegOp::LoadInt(one, *delta as i32));
                        let next = self.alloc_reg();
                        self.ops.push(RegOp::Add(next, num, one));
                        self.ops.push(RegOp::SetAttr(obj, sym, next));
                        self.ops.push(RegOp::Move(dst, if *prefix { next } else { num }));
                    }
                    Target::Private(base, field) => {
                        let obj = self.alloc_reg();
                        self.emit_target_read(base, obj);
                        let sym = self.sym(field);
                        let cur = self.alloc_reg();
                        self.ops.push(RegOp::GetPrivate(cur, obj, sym));
                        let num = self.alloc_reg();
                        self.ops.push(RegOp::Unary(num, UnaryOp::Plus, cur));
                        let one = self.alloc_reg();
                        self.ops.push(RegOp::LoadInt(one, *delta as i32));
                        let next = self.alloc_reg();
                        self.ops.push(RegOp::Add(next, num, one));
                        self.ops.push(RegOp::SetPrivate(obj, sym, next));
                        self.ops.push(RegOp::Move(dst, if *prefix { next } else { num }));
                    }
                    Target::Index(base, key_expr) => {
                        let obj = self.alloc_reg();
                        self.emit_target_read(base, obj);
                        let key = self.alloc_reg();
                        self.emit_expr(key_expr, key);
                        let cur = self.alloc_reg();
                        self.ops.push(RegOp::GetIndex(cur, obj, key));
                        let num = self.alloc_reg();
                        self.ops.push(RegOp::Unary(num, UnaryOp::Plus, cur));
                        let one = self.alloc_reg();
                        self.ops.push(RegOp::LoadInt(one, *delta as i32));
                        let next = self.alloc_reg();
                        self.ops.push(RegOp::Add(next, num, one));
                        self.ops.push(RegOp::SetIndex(obj, key, next));
                        self.ops.push(RegOp::Move(dst, if *prefix { next } else { num }));
                    }
                    Target::Expr(_) => {
                        self.fail("SyntaxError: invalid left-hand side expression in update");
                    }
                }
                self.next_reg = saved;
            }
            Expr::Delete(object, key) => {
                let saved = self.next_reg;
                let obj = self.alloc_reg();
                self.emit_target_read(object, obj);
                let key = self.eval_in_reg(key, false);
                self.ops.push(RegOp::Delete(dst, obj, key));
                self.next_reg = saved;
            }
            Expr::Template { tagged: false, parts } => {
                let saved = self.next_reg;
                let base = self.alloc_regs(parts.len());
                if self.is_failed() {
                    return;
                }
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
            Expr::Template { tagged: true, parts } => {
                let saved = self.next_reg;
                let frag = self.push_frag();
                self.ops.push(RegOp::FragNew(frag));
                for p in parts {
                    match p {
                        TplPart::Lit(_, nodes) => self.emit_nodes(nodes, frag),
                        TplPart::Expr(e) => {
                            let s = self.next_reg;
                            let r = self.alloc_reg();
                            self.emit_expr(e, r);
                            self.ops.push(RegOp::FragPushVal(frag, r));
                            self.next_reg = s;
                        }
                    }
                }
                self.ops.push(RegOp::FragFinish(dst, frag));
                self.pop_frag();
                self.next_reg = saved;
            }
            Expr::Markup(nodes) => {
                let saved = self.next_reg;
                let frag = self.push_frag();
                self.ops.push(RegOp::FragNew(frag));
                self.emit_nodes(nodes, frag);
                self.ops.push(RegOp::FragFinish(dst, frag));
                self.pop_frag();
                self.next_reg = saved;
            }
            Expr::Lambda(l) => {
                let cap_idx = self.build_capture_spec(l.captures.iter());
                let lam_idx = self.checked_u16(self.lambdas.len(), "lambdas");
                if self.is_failed() {
                    return;
                }
                self.lambdas.push(l.clone());
                self.ops.push(RegOp::MakeClosure(dst, lam_idx, cap_idx));
            }
            Expr::Class(def) => {
                self.emit_class(def, dst, false);
            }
            Expr::Await(x) => {
                self.emit_expr(x, dst);
                self.ops.push(RegOp::Await(dst, dst));
            }
            Expr::Spread(_) => {
                let msg = self.sym(&Rc::from("`...` spreads only inside an array or object literal"));
                self.ops.push(RegOp::RuntimeError(msg));
            }
        }
    }

    fn emit_class(&mut self, def: &Rc<ClassDef>, dst: u16, is_top_level: bool) {
        let saved = self.next_reg;
        let parent_reg = if let Some(p) = &def.parent {
            let r = self.alloc_reg();
            self.emit_expr(p, r);
            r
        } else {
            u16::MAX
        };
        let mut all_caps: Vec<Sym> = Vec::new();
        for l in def
            .ctor
            .iter()
            .chain(def.members.iter().filter_map(|m| m.value.as_ref()))
        {
            for n in &l.captures {
                if !all_caps.contains(n) {
                    all_caps.push(n.clone());
                }
            }
        }
        let cap_idx = self.build_capture_spec(all_caps.iter());
        let class_idx = self.checked_u16(self.classes.len(), "classes");
        if self.is_failed() {
            return;
        }
        self.classes.push(def.clone());
        self.ops
            .push(RegOp::MakeClass(dst, class_idx, cap_idx, parent_reg, is_top_level));
        self.next_reg = saved;
    }

    fn push_frag(&mut self) -> u16 {
        let slot = self.active_frags;
        if slot >= u16::MAX - 1 {
            self.fail("RangeError: function exceeds JSX fragment nesting limit");
            return 0;
        }
        self.active_frags += 1;
        self.max_frags = self.max_frags.max(self.active_frags);
        slot
    }

    fn pop_frag(&mut self) {
        self.active_frags = self.active_frags.saturating_sub(1);
    }

    fn push_elem(&mut self) -> u16 {
        let slot = self.active_elems;
        if slot >= u16::MAX - 1 {
            self.fail("RangeError: function exceeds JSX element nesting limit");
            return 0;
        }
        self.active_elems += 1;
        self.max_elems = self.max_elems.max(self.active_elems);
        slot
    }

    fn pop_elem(&mut self) {
        self.active_elems = self.active_elems.saturating_sub(1);
    }

    fn emit_attr_plan(&mut self, attrs: &[Attr]) -> u16 {
        let dyn_count = attrs
            .iter()
            .filter(|a| matches!(a.value, AttrVal::Expr(_) | AttrVal::Spread(_)))
            .count();
        let start = if dyn_count > 0 { self.alloc_regs(dyn_count) } else { 0 };
        if self.is_failed() {
            return 0;
        }
        let mut items = Vec::with_capacity(attrs.len());
        let mut reg_i = 0u16;
        for a in attrs {
            match &a.value {
                AttrVal::Str(s) => items.push(AttrItem::Str(a.name.clone(), s.clone())),
                AttrVal::Bare => items.push(AttrItem::Bare(a.name.clone())),
                AttrVal::Expr(e) => {
                    let s = self.next_reg;
                    self.emit_expr(e, start + reg_i);
                    self.next_reg = s;
                    reg_i += 1;
                    items.push(AttrItem::Reg(a.name.clone()));
                }
                AttrVal::Spread(e) => {
                    let s = self.next_reg;
                    let r = start + reg_i;
                    self.emit_expr(e, r);
                    self.ops.push(RegOp::JsxSpreadSnap(r, r));
                    self.next_reg = s;
                    reg_i += 1;
                    items.push(AttrItem::Spread);
                }
            }
        }
        let idx = self.checked_u16(self.attr_plans.len(), "attribute plans");
        if self.is_failed() {
            return 0;
        }
        self.attr_plans.push(AttrPlan { start, items });
        idx
    }

    fn emit_nodes(&mut self, nodes: &[Node], frag: u16) {
        let mut i = 0;
        while i < nodes.len() {
            if matches!(nodes[i], Node::Text(_) | Node::Special { .. }) {
                let mut run = Vec::new();
                while i < nodes.len() {
                    match &nodes[i] {
                        Node::Text(t) => run.push(StaticNode::Text(t.clone())),
                        Node::Special { text, id } => run.push(StaticNode::Special {
                            text: text.clone(),
                            id: id.get(),
                        }),
                        _ => break,
                    }
                    i += 1;
                }
                let idx = self.checked_u16(self.static_nodes.len(), "static markup runs");
                if self.is_failed() {
                    return;
                }
                self.static_nodes.push(run);
                self.ops.push(RegOp::FragPushStatic(frag, idx));
                continue;
            }
            let node = &nodes[i];
            i += 1;
            match node {
                Node::Child(e) => {
                    let saved = self.next_reg;
                    let r = self.alloc_reg();
                    self.emit_expr(e, r);
                    self.ops.push(RegOp::FragPushChild(frag, r));
                    self.next_reg = saved;
                }
                Node::DynSpecial(e) => {
                    let saved = self.next_reg;
                    let r = self.alloc_reg();
                    self.emit_expr(e, r);
                    self.ops.push(RegOp::FragPushDynSpecial(frag, r));
                    self.next_reg = saved;
                }
                Node::TokId(e) => {
                    let saved = self.next_reg;
                    let r = self.alloc_reg();
                    self.emit_expr(e, r);
                    self.ops.push(RegOp::FragPushTokId(frag, r));
                    self.next_reg = saved;
                }
                Node::Call { name, attrs, children } => {
                    let saved = self.next_reg;
                    let callee_reg = self.alloc_reg();
                    let first: Sym = Rc::from(name.split('.').next().unwrap());
                    let name_sym = self.sym(name);
                    let base_reg = match self.lookup_local(&first) {
                        Some((LocalSlot::Reg(r), tdz)) => {
                            if tdz {
                                let fsym = self.sym(&first);
                                self.ops.push(RegOp::CheckTdz(r, fsym));
                            }
                            self.leave_out(1);
                            r
                        }
                        Some((LocalSlot::Cell(c), _)) => {
                            let r = self.alloc_reg();
                            let fsym = self.sym(&first);
                            self.ops.push(RegOp::LoadCell(r, c, fsym));
                            r
                        }
                        None => u16::MAX,
                    };
                    // (A local is read anew each time.)
                    let ic = if base_reg == u16::MAX { self.alloc_ic() } else { 0 };
                    self.ops
                        .push(RegOp::ResolveComponent(callee_reg, name_sym, base_reg, ic));
                    let plan_idx = self.emit_attr_plan(attrs);
                    let elem = self.push_elem();
                    let open_pc = self.ops.len();
                    self.ops
                        .push(RegOp::ElemOpenCall(elem, frag, name_sym, callee_reg, plan_idx, 0));
                    self.next_reg = saved;
                    let child_reg = if children.is_empty() {
                        u16::MAX
                    } else {
                        let r = self.alloc_reg();
                        let cfrag = self.push_frag();
                        self.ops.push(RegOp::FragNew(cfrag));
                        self.emit_nodes(children, cfrag);
                        self.ops.push(RegOp::FragFinish(r, cfrag));
                        self.pop_frag();
                        r
                    };
                    self.ops.push(RegOp::ElemClose(elem, frag, child_reg));
                    let after = self.ops.len();
                    self.patch_jump(open_pc, after);
                    self.pop_elem();
                    self.next_reg = saved;
                }
                Node::Builtin { tag, attrs, children } if &**tag == "mount" => {
                    let saved = self.next_reg;
                    let plan_idx = self.emit_attr_plan(attrs);
                    let mut elements = children
                        .iter()
                        .filter(|c| !matches!(c, Node::Text(t) if t.trim().is_empty()));
                    let child_call = match (elements.next(), elements.next()) {
                        (Some(Node::Call { name, attrs, children }), None) => {
                            let has_children = children
                                .iter()
                                .any(|c| !matches!(c, Node::Text(t) if t.trim().is_empty()));
                            Some((name, attrs, has_children))
                        }
                        _ => None,
                    };
                    let child_local_reg = if let Some((cname, _, _)) = child_call
                        && let Some((slot, tdz)) = self.lookup_local(cname)
                    {
                        let r = self.alloc_reg();
                        match slot {
                            LocalSlot::Reg(lr) => {
                                if tdz {
                                    let csym = self.sym(cname);
                                    self.ops.push(RegOp::CheckTdz(lr, csym));
                                }
                                self.ops.push(RegOp::Move(r, lr));
                            }
                            LocalSlot::Cell(c) => {
                                let csym = self.sym(cname);
                                self.ops.push(RegOp::LoadCell(r, c, csym));
                            }
                        }
                        r
                    } else {
                        u16::MAX
                    };
                    let spec_idx = self.checked_u16(self.mount_specs.len(), "mount specs");
                    if self.is_failed() {
                        return;
                    }
                    self.mount_specs.push(MountSpec {
                        child_name: child_call.map(|(n, _, _)| n.clone()),
                        child_has_children: child_call.is_some_and(|(_, _, h)| h),
                        child_local_reg,
                    });
                    let elem = self.push_elem();
                    self.ops.push(RegOp::MountOpen(elem, frag, plan_idx, spec_idx));
                    self.next_reg = saved;
                    if let Some((_, cattrs, _)) = child_call {
                        let cattr_plan = self.emit_attr_plan(cattrs);
                        self.ops.push(RegOp::MountClose(elem, frag, cattr_plan));
                    }
                    self.pop_elem();
                    self.next_reg = saved;
                }
                Node::Builtin { tag, attrs, children } => {
                    let saved = self.next_reg;
                    let tag_sym = self.sym(tag);
                    let plan_idx = self.emit_attr_plan(attrs);
                    let elem = self.push_elem();
                    let open_pc = self.ops.len();
                    self.ops.push(RegOp::ElemOpenBuiltin(elem, frag, tag_sym, plan_idx, 0));
                    self.next_reg = saved;
                    self.emit_nodes(children, frag);
                    self.ops.push(RegOp::ElemClose(elem, frag, u16::MAX));
                    let after = self.ops.len();
                    self.patch_jump(open_pc, after);
                    self.pop_elem();
                    self.next_reg = saved;
                }
                Node::Text(_) | Node::Special { .. } => unreachable!(),
            }
            if self.is_failed() {
                return;
            }
        }
    }

    /// Emit a call target into `cf`, returning `Some(recv_reg)` when the callee is a property,
    /// index, or private-member lookup so `this` is preserved (matching JS `a['m']()`, `a?.m()`).
    fn emit_callee_with_recv(&mut self, callee: &Expr, cf: u16) -> Option<u16> {
        match callee {
            Expr::Attr(base, field) => {
                if matches!(&**base, Expr::Var(v) if &**v == "super") {
                    let sym = self.sym(field);
                    self.ops.push(RegOp::SuperGet(cf, sym));
                    let recv = self.alloc_reg();
                    self.emit_var(&Rc::from("this"), recv);
                    return Some(recv);
                }
                let recv = self.alloc_reg();
                self.emit_expr(base, recv);
                let sym = self.sym(field);
                self.ops.push(RegOp::GetAttr(cf, recv, sym));
                Some(recv)
            }
            Expr::Index(base, idx) => {
                let recv = self.alloc_reg();
                self.emit_expr(base, recv);
                let k = self.alloc_reg();
                self.emit_expr(idx, k);
                self.ops.push(RegOp::GetIndex(cf, recv, k));
                Some(recv)
            }
            Expr::OptAttr(base, field) => {
                let recv = self.alloc_reg();
                self.emit_expr(base, recv);
                let check = self.ops.len();
                self.ops.push(RegOp::OptCheck(recv, 0));
                if let Some(c) = self.opt_chains.last_mut() {
                    c.push(check);
                } else {
                    self.fail("SyntaxError: optional property access outside optional chain");
                }
                let sym = self.sym(field);
                self.ops.push(RegOp::GetAttr(cf, recv, sym));
                Some(recv)
            }
            Expr::OptIndex(base, idx) => {
                let recv = self.alloc_reg();
                self.emit_expr(base, recv);
                let check = self.ops.len();
                self.ops.push(RegOp::OptCheck(recv, 0));
                if let Some(c) = self.opt_chains.last_mut() {
                    c.push(check);
                } else {
                    self.fail("SyntaxError: optional index access outside optional chain");
                }
                let k = self.alloc_reg();
                self.emit_expr(idx, k);
                self.ops.push(RegOp::GetIndex(cf, recv, k));
                Some(recv)
            }
            Expr::Private(base, field) => {
                let recv = self.alloc_reg();
                self.emit_expr(base, recv);
                let sym = self.sym(field);
                self.ops.push(RegOp::GetPrivate(cf, recv, sym));
                Some(recv)
            }
            _ => {
                self.emit_expr(callee, cf);
                None
            }
        }
    }

    fn build_capture_spec<'a>(&mut self, names: impl Iterator<Item = &'a Sym>) -> u16 {
        let mut slots = Vec::new();
        let mut outer_names = Vec::new();
        for name in names {
            if let Some((slot, _)) = self.lookup_local(name) {
                slots.push((name.clone(), slot));
            } else {
                outer_names.push(name.clone());
            }
        }
        let cap_idx = self.checked_u16(self.captures.len(), "capture specs");
        if self.is_failed() {
            return 0;
        }
        self.captures.push(CaptureSpec { slots, outer_names });
        cap_idx
    }

    fn emit_target_write_reg(&mut self, t: &Target, val: u16) {
        match t {
            Target::Var(name) => {
                let sym = self.sym(name);
                if let Some((slot, tdz)) = self.lookup_local(name) {
                    match slot {
                        LocalSlot::Reg(r) => {
                            if tdz {
                                self.ops.push(RegOp::CheckTdz(r, sym));
                            }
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
            Target::Private(base, field) => {
                let saved = self.next_reg;
                let obj = self.alloc_reg();
                self.emit_target_read(base, obj);
                let sym = self.sym(field);
                self.ops.push(RegOp::SetPrivate(obj, sym, val));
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
            Target::Expr(_) => self.fail("SyntaxError: invalid left-hand side in assignment"),
        }
    }

    fn emit_params(
        &mut self,
        params: &[Param],
        bind_this: bool,
        bind_super: bool,
        self_name: Option<&Sym>,
        bind_priv: bool,
    ) -> ParamSlots {
        let mut param_slots = Vec::new();
        let mut rest_param = None;
        let mut simple = true;
        // Pass 1: reserve slots for ALL parameters, `...rest`, and special bindings (`this`,
        // `super`, `self_name`, `\0private.context`) before emitting any default expression so
        // temporaries in an earlier default never overlap a later slot.
        let mut reserved: Vec<(&Param, LocalSlot)> = Vec::with_capacity(params.len());
        let mut rest_binding: Option<(&Sym, LocalSlot)> = None;
        for p in params {
            if p.rest {
                if self.is_virtual_rest_var(&p.name) {
                    break;
                }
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
        let self_slot = self_name.map(|n| {
            simple = false;
            let slot = self.alloc_slot(n);
            self.bind(n, slot, Life::Ready, false);
            slot
        });
        let priv_slot = if bind_priv {
            simple = false;
            let sym: Sym = Rc::from("\0private.context");
            let slot = self.alloc_slot(&sym);
            self.bind(&sym, slot, Life::Ready, false);
            Some(slot)
        } else {
            None
        };
        let super_slot = if bind_super {
            simple = false;
            let sym: Sym = Rc::from("super");
            let slot = self.alloc_slot(&sym);
            self.bind(&sym, slot, Life::Ready, false);
            Some(slot)
        } else {
            None
        };
        let this_slot = if bind_this {
            let this_sym: Sym = Rc::from("this");
            let slot = self.alloc_slot(&this_sym);
            self.bind(&this_sym, slot, Life::Ready, false);
            Some(slot)
        } else {
            None
        };
        // Pass 2: bind each parameter in order, emitting default initializers using scratch
        // registers strictly above all parameter and special slots.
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
            self.bind(&p.name, slot, Life::Ready, false);
        }
        if let Some((name, slot)) = rest_binding {
            self.bind(name, slot, Life::Ready, false);
        }
        ParamSlots {
            param_slots,
            rest_param,
            this_slot,
            super_slot,
            self_slot,
            priv_slot,
            simple,
        }
    }

    fn emit_props(
        &mut self,
        pp: &[Param],
        bind_this: bool,
        bind_super: bool,
        self_name: Option<&Sym>,
        bind_priv: bool,
    ) -> ParamSlots {
        let props_reg = self.alloc_reg();
        let param_slots = vec![LocalSlot::Reg(props_reg)];
        let mut simple = true;
        let self_slot = if let Some(sname) = self_name {
            simple = false;
            let slot = self.alloc_slot(sname);
            self.bind(sname, slot, Life::Ready, false);
            Some(slot)
        } else {
            None
        };
        let priv_slot = if bind_priv {
            simple = false;
            let sym: Sym = Rc::from("\0private.context");
            let slot = self.alloc_slot(&sym);
            self.bind(&sym, slot, Life::Ready, false);
            Some(slot)
        } else {
            None
        };
        let super_slot = if bind_super {
            simple = false;
            let sym: Sym = Rc::from("super");
            let slot = self.alloc_slot(&sym);
            self.bind(&sym, slot, Life::Ready, false);
            Some(slot)
        } else {
            None
        };
        let this_slot = if bind_this {
            let this_sym: Sym = Rc::from("this");
            let slot = self.alloc_slot(&this_sym);
            self.bind(&this_sym, slot, Life::Ready, false);
            Some(slot)
        } else {
            None
        };
        if !pp.is_empty() {
            let first_sym = self.sym(&pp[0].name);
            self.ops.push(RegOp::RequirePropObj(props_reg, first_sym));
        }
        for p in pp {
            let slot = self.alloc_slot(&p.name);
            let sym = self.sym(&p.name);
            match slot {
                LocalSlot::Reg(r) => {
                    self.ops.push(RegOp::GetPropDestr(r, props_reg, sym));
                    if let Some(default) = &p.default {
                        let skip = self.ops.len();
                        self.ops.push(RegOp::JumpIfNotUndef(r, 0));
                        let saved = self.next_reg;
                        self.emit_expr(default, r);
                        self.next_reg = saved;
                        let end = self.ops.len();
                        self.patch_jump(skip, end);
                    }
                }
                LocalSlot::Cell(c) => {
                    let saved = self.next_reg;
                    let tmp = self.alloc_reg();
                    self.ops.push(RegOp::GetPropDestr(tmp, props_reg, sym));
                    if let Some(default) = &p.default {
                        let skip = self.ops.len();
                        self.ops.push(RegOp::JumpIfNotUndef(tmp, 0));
                        self.emit_expr(default, tmp);
                        let end = self.ops.len();
                        self.patch_jump(skip, end);
                    }
                    self.ops.push(RegOp::NewCell(c, tmp));
                    self.next_reg = saved;
                }
            }
            self.bind(&p.name, slot, Life::Ready, false);
        }
        ParamSlots {
            param_slots,
            rest_param: None,
            this_slot,
            super_slot,
            self_slot,
            priv_slot,
            simple,
        }
    }

    /// Note in each `Return` how many registers can have been written by then: those in use up to
    /// it or, inside a loop, up to the end of the outermost loop around it.
    fn bound_returns(&mut self) {
        // Where the loop around the position starts and ends.
        let mut outermost: Option<(usize, usize)> = None;
        for at in (0..self.ops.len()).rev() {
            match self.ops[at] {
                RegOp::JumpBack(start, _) if outermost.is_none_or(|(start, _)| at < start) => {
                    outermost = Some((start as usize, at));
                }
                RegOp::Return(r, _) => {
                    let end = match outermost {
                        Some((start, end)) if at >= start => end,
                        _ => at,
                    };
                    let known = self.highs.partition_point(|&(pc, _)| pc as usize <= end);
                    let written = self.highs[..known].last().map_or(0, |&(_, n)| n);
                    self.ops[at] = RegOp::Return(r, written);
                }
                _ => {}
            }
        }
    }

    fn finish(
        mut self,
        ps: ParamSlots,
        is_async: bool,
        name: Option<Sym>,
        file: Option<Sym>,
        start_line: u32,
    ) -> Result<Rc<Chunk>, String> {
        if let Some(err) = self.error {
            return Err(err);
        }
        self.bound_returns();
        let virtual_rest = self.virtual_rest_name.is_some();
        let fast_frame = !is_async
            && ps.simple
            && self.next_cell == 0
            && self.next_iter == 0
            && self.max_frags == 0
            && self.max_elems == 0
            && !matches!(ps.this_slot, Some(LocalSlot::Cell(_)))
            && ps.super_slot.is_none()
            && ps.self_slot.is_none()
            && ps.priv_slot.is_none();
        static NEXT_CHUNK_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Ok(Rc::new(Chunk {
            id: NEXT_CHUNK_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            ops: self.ops,
            consts: self.consts,
            methods: self
                .syms
                .iter()
                .map(|name| crate::intrinsic::method_name(name))
                .collect(),
            syms: self.syms,
            lambdas: self.lambdas,
            classes: self.classes,
            captures: self.captures,
            spreads: self.spreads,
            map_spreads: self.map_spreads,
            attr_plans: self.attr_plans,
            static_nodes: self.static_nodes,
            mount_specs: self.mount_specs,
            handlers: self.handlers,
            param_slots: ps.param_slots,
            rest_param: ps.rest_param,
            this_slot: ps.this_slot,
            super_slot: ps.super_slot,
            self_slot: ps.self_slot,
            priv_slot: ps.priv_slot,
            num_regs: self.max_reg.max(1),
            num_cells: self.next_cell,
            num_iters: self.next_iter,
            num_frags: self.max_frags,
            num_elems: self.max_elems,
            num_ic: self.next_ic,
            last_place: LastPlace::default(),
            virtual_rest,
            fast_frame,
            name,
            file,
            start_line,
            line_table: self.line_table,
        }))
    }
}

struct ParamSlots {
    param_slots: Vec<LocalSlot>,
    rest_param: Option<LocalSlot>,
    this_slot: Option<LocalSlot>,
    super_slot: Option<LocalSlot>,
    self_slot: Option<LocalSlot>,
    priv_slot: Option<LocalSlot>,
    simple: bool,
}

pub(crate) fn compile_func(f: &Func) -> Result<Rc<Chunk>, String> {
    let mut captured = HashSet::new();
    for p in f.props.as_deref().unwrap_or(&f.params) {
        if let Some(d) = &p.default {
            collect_captures_expr(d, &mut captured);
        }
    }
    collect_captures_stmts(&f.body, &mut captured);
    let vrest = if !f.is_async && f.props.is_none() {
        detect_virtual_rest(&f.params, &f.body, &captured)
    } else {
        None
    };
    let mut c = Compiler::new(captured, vrest);
    let ps = match &f.props {
        Some(pp) => c.emit_props(pp, !f.arrow && f.uses_this, false, None, false),
        None => c.emit_params(&f.params, !f.arrow && f.uses_this, false, None, false),
    };
    c.emit_stmts(&f.body);
    let ret = c.alloc_reg();
    c.ops.push(RegOp::LoadUndef(ret));
    c.ops.push(RegOp::Return(ret, 0));
    c.finish(
        ps,
        f.is_async,
        Some(f.name.clone()),
        Some(f.loc.file.clone()),
        f.loc.line,
    )
}

pub(crate) fn compile_lambda(l: &Lambda) -> Result<Rc<Chunk>, String> {
    let mut captured = HashSet::new();
    for p in l.props.as_deref().unwrap_or(&l.params) {
        if let Some(d) = &p.default {
            collect_captures_expr(d, &mut captured);
        }
    }
    match &l.body {
        LambdaBody::Expr(e) => collect_captures_expr(e, &mut captured),
        LambdaBody::Block(b) => collect_captures_stmts(b, &mut captured),
    }
    let bind_priv = !l.arrow
        && (l.captures.iter().any(|c| &**c == "\0private.context")
            || captured.contains(&Rc::from("\0private.context")));
    let vrest = if !l.is_async && l.props.is_none() {
        match &l.body {
            LambdaBody::Block(b) => detect_virtual_rest(&l.params, b, &captured),
            LambdaBody::Expr(e) => {
                let ret = [Stmt::Return(e.clone())];
                detect_virtual_rest(&l.params, &ret, &captured)
            }
        }
    } else {
        None
    };
    let mut c = Compiler::new(captured, vrest);
    let ps = match &l.props {
        Some(pp) => c.emit_props(
            pp,
            !l.arrow && l.uses_this,
            !l.arrow && l.uses_super,
            l.self_name.as_ref(),
            bind_priv,
        ),
        None => c.emit_params(
            &l.params,
            !l.arrow && l.uses_this,
            !l.arrow && l.uses_super,
            l.self_name.as_ref(),
            bind_priv,
        ),
    };
    match &l.body {
        LambdaBody::Expr(e) => {
            let ret = c.alloc_reg();
            c.emit_expr(e, ret);
            c.ops.push(RegOp::Return(ret, 0));
        }
        LambdaBody::Block(b) => {
            c.emit_stmts(b);
            let ret = c.alloc_reg();
            c.ops.push(RegOp::LoadUndef(ret));
            c.ops.push(RegOp::Return(ret, 0));
        }
    }
    c.finish(ps, l.is_async, None, None, 0)
}

pub(crate) fn compile_expr(expr: &Expr, top_level_class: bool) -> Result<Rc<Chunk>, String> {
    let mut captured = HashSet::new();
    collect_captures_expr(expr, &mut captured);
    let mut c = Compiler::new(captured, None);
    let ps = c.emit_params(&[], false, false, None, false);
    let ret = c.alloc_reg();
    if top_level_class && let Expr::Class(def) = expr {
        c.emit_class(def, ret, true);
    } else {
        c.emit_expr(expr, ret);
    }
    c.ops.push(RegOp::Return(ret, 0));
    c.finish(ps, false, None, None, 0)
}
