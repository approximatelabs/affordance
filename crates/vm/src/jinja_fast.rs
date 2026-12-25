//! Native fast paths for the converted Jinja runtime (`views/common/jinja.tsx`).
//!
//! Converted HuggingFace chat templates call `J.t`, `J.attr`, `J.eq`, `J.call`, `J.test`,
//! `J.setattr`, `J.add`, `J.iter`, `J.has`, `J.join`, etc. tens of thousands of times per turn.
//! Registering the `jinja.tsx` classes once on module init lets the register VM execute the hot
//! cases directly on registers with zero JS call frames while preserving exact `Data`/`DataDict`
//! provenance semantics and falling back to the JS helpers for cold or error paths.
use crate::interp::{Interp, RResult};
use crate::regvm::FastNative;
use crate::value::{Class, ClassBrand, Map, Obj, Value};
use std::rc::Rc;

/// Classes and slow-path JS helpers registered by `views/common/jinja.tsx` on module load.
/// Brands (`Class::brand`) are stable across renders so values cached in `memoScan` match.
#[derive(Clone)]
pub(crate) struct JinjaClasses {
    pub data: Rc<Class>,
    pub data_dict: Rc<Class>,
    pub namespace: Rc<Class>,
    pub loop_cls: Rc<Class>,
    pub data_brand: ClassBrand,
    pub data_dict_brand: ClassBrand,
    pub namespace_brand: ClassBrand,
    pub loop_brand: ClassBrand,
    pub cycler_brand: ClassBrand,
    pub joiner_brand: ClassBrand,
    pub attr_slow: Value,
    pub item_slow: Value,
    pub iter_slow: Value,
    pub test_slow: Value,
    pub str_slow: Value,
    pub concat_slow: Value,
    pub join_slow: Value,
    pub add_slow: Value,
    pub namespace_slow: Value,
    pub dict_slow: Value,
    pub slice_slow: Value,
    pub filter_slow: Value,
    pub neg_slow: Value,
    pub unpack_slow: Value,
}

#[inline]
fn has_brand(m: &Obj<Map>, brand: ClassBrand) -> bool {
    m.class().is_some_and(|c| c.brand() == brand)
}

#[inline]
fn is_data(jc: &JinjaClasses, m: &Obj<Map>) -> bool {
    has_brand(m, jc.data_brand)
}

#[inline]
fn is_data_dict(jc: &JinjaClasses, m: &Obj<Map>) -> bool {
    has_brand(m, jc.data_dict_brand)
}

#[inline]
fn is_dict_method(name: &str) -> bool {
    matches!(
        name,
        "get" | "items" | "keys" | "values" | "copy" | "update" | "pop" | "popitem" | "setdefault" | "clear"
    )
}

/// Extract text from a `Data` instance, caching `_text` if unfrozen (matches `textOf` in `jinja.tsx`).
fn data_text(m: &Obj<Map>) -> Option<Rc<str>> {
    {
        let r = m.read();
        if let Some(Value::Str(s)) = r.get("_text") {
            return Some(s.to_rc());
        }
        let Some(Value::List(ps)) = r.get("pieces") else {
            return None;
        };
        let ps = ps.read();
        let text: Rc<str> = if ps.len() == 1 {
            let Value::List(p0) = &ps[0] else { return None };
            let p0 = p0.read();
            let Value::Str(s) = p0.first()? else { return None };
            s.to_rc()
        } else {
            let mut cap = 0usize;
            for item in ps.iter() {
                let Value::List(p) = item else { return None };
                let p = p.read();
                let Value::Str(s) = p.first()? else { return None };
                cap += s.len();
            }
            let mut buf = String::with_capacity(cap);
            for item in ps.iter() {
                let Value::List(p) = item else { unreachable!() };
                let p = p.read();
                let Value::Str(s) = &p[0] else { unreachable!() };
                buf.push_str(s);
            }
            Rc::from(buf)
        };
        drop(ps);
        drop(r);
        if !m.is_frozen()
            && let Ok(mut w) = m.write()
        {
            w.insert(Rc::from("_text"), Value::Str(text.clone().into()));
        }
        Some(text)
    }
}

/// Fast non-empty check for `Data` without concatenating `pieces`.
fn data_nonempty(m: &Obj<Map>) -> Option<bool> {
    let r = m.read();
    if let Some(Value::Str(s)) = r.get("_text") {
        return Some(!s.is_empty());
    }
    let Some(Value::List(ps)) = r.get("pieces") else {
        return None;
    };
    let ps = ps.read();
    for item in ps.iter() {
        let Value::List(p) = item else { return None };
        let p = p.read();
        let Value::Str(s) = p.first()? else { return None };
        if !s.is_empty() {
            return Some(true);
        }
    }
    Some(false)
}

#[inline]
fn mk_data(jc: &JinjaClasses, pieces: Vec<Value>, text: Option<Rc<str>>) -> Value {
    let mut map = Map::default();
    map.insert(Rc::from("pieces"), Value::list(pieces));
    map.insert(Rc::from("_text"), text.map_or(Value::Undef, |s| Value::Str(s.into())));
    Value::Map(Rc::new(Obj::instance(map, jc.data.clone())))
}

#[inline]
fn mk_single_data(jc: &JinjaClasses, s: Rc<str>) -> Value {
    let piece = Value::list(vec![Value::Str(s.clone().into()), Value::Bool(true)]);
    mk_data(jc, vec![piece], Some(s))
}

#[inline]
fn unwrap_str(jc: &JinjaClasses, v: &Value) -> Option<Rc<str>> {
    match v {
        Value::Str(s) => Some(s.to_rc()),
        Value::Map(m) if is_data(jc, m) => data_text(m),
        _ => None,
    }
}

/// Coalesce `Str | Data | Undef` items into a `Data` of merged `(text, is_data)` runs.
fn merge_piece_runs(jc: &JinjaClasses, items: &[Value]) -> Option<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut cur_buf = String::new();
    let mut cur_d: i8 = -1; // -1 none, 0 false, 1 true

    let mut push_run = |txt: &str, d: bool| {
        if txt.is_empty() {
            return;
        }
        let d_tag = if d { 1i8 } else { 0i8 };
        if cur_d == d_tag {
            cur_buf.push_str(txt);
        } else {
            if cur_d != -1 {
                let s = std::mem::take(&mut cur_buf);
                out.push(Value::list(vec![Value::string(s), Value::Bool(cur_d == 1)]));
            }
            cur_buf.push_str(txt);
            cur_d = d_tag;
        }
    };

    for x in items {
        match x {
            Value::Str(s) => push_run(s, false),
            Value::Undef => {}
            Value::Map(m) if is_data(jc, m) => {
                let r = m.read();
                let Some(Value::List(ps)) = r.get("pieces") else {
                    return None;
                };
                let ps = ps.read();
                for item in ps.iter() {
                    let Value::List(p) = item else { return None };
                    let p = p.read();
                    let (Some(Value::Str(txt)), Some(Value::Bool(d))) = (p.first(), p.get(1)) else {
                        return None;
                    };
                    push_run(txt, *d);
                }
            }
            _ => return None,
        }
    }
    if cur_d != -1 {
        out.push(Value::list(vec![Value::string(cur_buf), Value::Bool(cur_d == 1)]));
    }
    Some(mk_data(jc, out, None))
}

#[inline]
fn fast_t(jc: &JinjaClasses, v: &Value) -> Option<bool> {
    Some(match v {
        Value::Bool(b) => *b,
        Value::Undef | Value::None => false,
        Value::Int(n) => *n != 0,
        Value::Float(f) => *f != 0.0 && !f.is_nan(),
        Value::Str(s) => !s.is_empty(),
        Value::List(l) => !l.read().is_empty(),
        Value::Map(m) => {
            if is_data(jc, m) {
                data_nonempty(m)?
            } else {
                !m.read().is_empty()
            }
        }
        Value::Coll(c) => !c.read().is_empty(),
        _ => true,
    })
}

fn fast_eq(jc: &JinjaClasses, a: &Value, b: &Value, depth: u8) -> Option<bool> {
    if depth > 32 {
        return None;
    }
    // Fast scalar path before checking Data.
    match (a, b) {
        (Value::Str(x), Value::Str(y)) => return Some(**x == **y),
        (Value::Int(x), Value::Int(y)) => return Some(x == y),
        (Value::Bool(x), Value::Bool(y)) => return Some(x == y),
        (Value::None, Value::None) | (Value::Undef, Value::Undef) => return Some(true),
        (Value::None | Value::Undef, Value::None | Value::Undef) => return Some(false),
        _ => {}
    }
    let a_data = matches!(a, Value::Map(m) if is_data(jc, m));
    let b_data = matches!(b, Value::Map(m) if is_data(jc, m));
    if a_data || b_data {
        let sa = if a_data {
            let Value::Map(m) = a else { unreachable!() };
            data_text(m)?
        } else if let Value::Str(s) = a {
            s.to_rc()
        } else {
            return Some(false);
        };
        let sb = if b_data {
            let Value::Map(m) = b else { unreachable!() };
            data_text(m)?
        } else if let Value::Str(s) = b {
            s.to_rc()
        } else {
            return Some(false);
        };
        return Some(*sa == *sb);
    }
    if crate::jsvalue::strict_eq(a, b) {
        return Some(true);
    }
    match (a, b) {
        (Value::Str(_), _) | (_, Value::Str(_)) | (Value::Undef | Value::None, _) | (_, Value::Undef | Value::None) => {
            Some(false)
        }
        (Value::Int(_) | Value::Float(_) | Value::Bool(_), Value::Int(_) | Value::Float(_) | Value::Bool(_)) => {
            let na = match a {
                Value::Int(n) => *n as f64,
                Value::Float(f) => *f,
                Value::Bool(b) => {
                    if *b {
                        1.0
                    } else {
                        0.0
                    }
                }
                _ => unreachable!(),
            };
            let nb = match b {
                Value::Int(n) => *n as f64,
                Value::Float(f) => *f,
                Value::Bool(b) => {
                    if *b {
                        1.0
                    } else {
                        0.0
                    }
                }
                _ => unreachable!(),
            };
            Some(na == nb)
        }
        (Value::List(la), Value::List(lb)) => {
            let la = la.read();
            let lb = lb.read();
            if la.len() != lb.len() {
                return Some(false);
            }
            for (x, y) in la.iter().zip(lb.iter()) {
                if !fast_eq(jc, x, y, depth + 1)? {
                    return Some(false);
                }
            }
            Some(true)
        }
        (Value::Map(ma), Value::Map(mb)) => {
            let ma = ma.read();
            let mb = mb.read();
            if ma.len() != mb.len() {
                return Some(false);
            }
            for (k, va) in ma.iter() {
                let Some(vb) = mb.get(k) else {
                    return Some(false);
                };
                if !fast_eq(jc, va, vb, depth + 1)? {
                    return Some(false);
                }
            }
            Some(true)
        }
        _ => Some(false),
    }
}

fn fast_order(jc: &JinjaClasses, a: &Value, b: &Value) -> Option<i8> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => {
            return Some(if x < y {
                -1
            } else if x > y {
                1
            } else {
                0
            });
        }
        (Value::Str(x), Value::Str(y)) => {
            return Some(if **x < **y {
                -1
            } else if **x > **y {
                1
            } else {
                0
            });
        }
        _ => {}
    }
    if let (Some(sa), Some(sb)) = (unwrap_str(jc, a), unwrap_str(jc, b)) {
        return Some(if *sa < *sb {
            -1
        } else if *sa > *sb {
            1
        } else {
            0
        });
    }
    let to_num = |v: &Value| match v {
        Value::Int(n) => Some(*n as f64),
        Value::Float(f) if !f.is_nan() => Some(*f),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    };
    if let (Some(x), Some(y)) = (to_num(a), to_num(b)) {
        return Some(if x < y {
            -1
        } else if x > y {
            1
        } else {
            0
        });
    }
    None
}

#[inline]
fn fast_dict_get(jc: &JinjaClasses, m: &Obj<Map>, key: &Value, default: Option<&Value>) -> Option<Value> {
    let k = match key {
        Value::Str(s) => Some(s.to_rc()),
        Value::Map(km) if is_data(jc, km) => Some(data_text(km)?),
        _ => None,
    };
    if let Some(k) = k
        && let Some(val) = m.read().get(&*k)
    {
        return Some(val.clone());
    }
    Some(match default {
        None | Some(Value::Undef) => Value::None,
        Some(v) => v.clone(),
    })
}

fn fast_dict_items(jc: &JinjaClasses, m: &Obj<Map>) -> Value {
    let dd = is_data_dict(jc, m);
    let r = m.read();
    let mut out = Vec::with_capacity(r.len());
    for (k, v) in r.iter() {
        let kv = if dd {
            mk_single_data(jc, k.clone())
        } else {
            Value::Str(k.clone().into())
        };
        out.push(Value::list(vec![kv, v.clone()]));
    }
    Value::list(out)
}

fn fast_dict_keys(jc: &JinjaClasses, m: &Obj<Map>) -> Value {
    let dd = is_data_dict(jc, m);
    let r = m.read();
    let mut out = Vec::with_capacity(r.len());
    for k in r.keys() {
        out.push(if dd {
            mk_single_data(jc, k.clone())
        } else {
            Value::Str(k.clone().into())
        });
    }
    Value::list(out)
}

fn fast_dict_values(m: &Obj<Map>) -> Value {
    let r = m.read();
    Value::list(r.values().cloned().collect())
}

fn fast_loop_attr(m: &Obj<Map>, name: &str) -> Option<Value> {
    let r = m.read();
    let idx0 = match r.get("index0") {
        Some(Value::Int(n)) => *n,
        _ => return None,
    };
    let len = match r.get("length") {
        Some(Value::Int(n)) => *n,
        _ => return None,
    };
    match name {
        "index0" => Some(Value::Int(idx0)),
        "index" => Some(Value::Int(idx0 + 1)),
        "length" => Some(Value::Int(len)),
        "first" => Some(Value::Bool(idx0 == 0)),
        "last" => Some(Value::Bool(idx0 == len - 1)),
        "revindex" => Some(Value::Int(len - idx0)),
        "revindex0" => Some(Value::Int(len - idx0 - 1)),
        "depth0" => r.get("depth0").cloned(),
        "depth" => match r.get("depth0") {
            Some(Value::Int(d)) => Some(Value::Int(d + 1)),
            _ => None,
        },
        "previtem" => {
            if idx0 > 0
                && let Some(Value::List(items)) = r.get("items")
            {
                Some(items.read().get((idx0 - 1) as usize).cloned().unwrap_or(Value::Undef))
            } else {
                Some(Value::Undef)
            }
        }
        "nextitem" => {
            if idx0 < len - 1
                && let Some(Value::List(items)) = r.get("items")
            {
                Some(items.read().get((idx0 + 1) as usize).cloned().unwrap_or(Value::Undef))
            } else {
                Some(Value::Undef)
            }
        }
        _ => None,
    }
}

fn fast_attr(jc: &JinjaClasses, o: &Value, name: &Value) -> Option<Value> {
    let key = unwrap_str(jc, name)?;
    match o {
        Value::Map(m) => {
            if is_data(jc, m) {
                return None;
            }
            if let Some(cls) = m.class() {
                let b = cls.brand();
                if b == jc.namespace_brand {
                    return Some(m.read().get(&*key).cloned().unwrap_or(Value::Undef));
                }
                if b == jc.loop_brand {
                    return fast_loop_attr(m, &key);
                }
                if b == jc.cycler_brand || b == jc.joiner_brand {
                    return None;
                }
            }
            if !is_dict_method(&key) {
                if crate::observe::active() {
                    crate::observe::field(o, &key);
                }
                return Some(m.read().get(&*key).cloned().unwrap_or(Value::Undef));
            }
            match &*key {
                "get" => Some(Value::Bound(Rc::new((
                    Value::Native(Rc::<str>::from("\0jinja_dict_get").into()),
                    Value::Undef,
                    vec![o.clone()],
                )))),
                "items" => Some(Value::Bound(Rc::new((
                    Value::Native(Rc::<str>::from("\0jinja_dict_items").into()),
                    Value::Undef,
                    vec![o.clone()],
                )))),
                "keys" => Some(Value::Bound(Rc::new((
                    Value::Native(Rc::<str>::from("\0jinja_dict_keys").into()),
                    Value::Undef,
                    vec![o.clone()],
                )))),
                "values" => Some(Value::Bound(Rc::new((
                    Value::Native(Rc::<str>::from("\0jinja_dict_values").into()),
                    Value::Undef,
                    vec![o.clone()],
                )))),
                _ => None,
            }
        }
        Value::None => Some(Value::Undef),
        _ => None,
    }
}

fn fast_item(jc: &JinjaClasses, o: &Value, key: &Value) -> Option<Value> {
    match o {
        Value::None => Some(Value::Undef),
        Value::List(l) => match key {
            Value::Int(i) => {
                let l = l.read();
                let idx = if *i < 0 { *i + l.len() as i64 } else { *i };
                if idx >= 0 && (idx as usize) < l.len() {
                    Some(l[idx as usize].clone())
                } else {
                    Some(Value::Undef)
                }
            }
            _ => None,
        },
        Value::Map(m) => {
            if is_data(jc, m) {
                return None;
            }
            if let Some(cls) = m.class() {
                let b = cls.brand();
                if b == jc.loop_brand || b == jc.cycler_brand || b == jc.joiner_brand {
                    return None;
                }
            }
            let k = unwrap_str(jc, key)?;
            if crate::observe::active() {
                crate::observe::field(o, &k);
            }
            if let Some(val) = m.read().get(&*k) {
                return Some(val.clone());
            }
            if !is_dict_method(&k) || has_brand(m, jc.namespace_brand) {
                return Some(Value::Undef);
            }
            None
        }
        _ => None,
    }
}

fn fast_has(jc: &JinjaClasses, a: &Value, b: &Value) -> Option<bool> {
    if matches!(b, Value::Undef) {
        return Some(false);
    }
    if let Some(bs) = unwrap_str(jc, b) {
        let sa = unwrap_str(jc, a)?;
        return Some(bs.contains(&*sa));
    }
    match b {
        Value::List(l) => {
            let l = l.read();
            for item in l.iter() {
                if fast_eq(jc, item, a, 0)? {
                    return Some(true);
                }
            }
            Some(false)
        }
        Value::Map(m) => {
            if let Some(sa) = unwrap_str(jc, a) {
                Some(m.read().contains_key(&*sa))
            } else {
                Some(false)
            }
        }
        _ => None,
    }
}

fn fast_add(jc: &JinjaClasses, a: &Value, b: &Value) -> Option<Value> {
    match (a, b) {
        (Value::Str(sa), Value::Str(sb)) => {
            if sa.is_empty() {
                return Some(b.clone());
            }
            if sb.is_empty() {
                return Some(a.clone());
            }
            let mut s = String::with_capacity(sa.len() + sb.len());
            s.push_str(sa);
            s.push_str(sb);
            Some(Value::string(s))
        }
        (Value::Int(x), Value::Int(y)) => Some(match x.checked_add(*y) {
            Some(n) => Value::Int(n),
            None => Value::Float(*x as f64 + *y as f64),
        }),
        (Value::List(la), Value::List(lb)) => {
            if Rc::strong_count(la) == 1
                && !la.is_frozen()
                && let Ok(mut w) = la.write()
            {
                let lb_r = lb.read();
                w.extend(lb_r.iter().cloned());
                drop(w);
                return Some(a.clone());
            }
            let la = la.read();
            let lb = lb.read();
            let mut out = Vec::with_capacity(la.len() + lb.len());
            out.extend(la.iter().cloned());
            out.extend(lb.iter().cloned());
            Some(Value::list(out))
        }
        (Value::Int(_) | Value::Float(_) | Value::Bool(_), Value::Int(_) | Value::Float(_) | Value::Bool(_)) => {
            let x = match a {
                Value::Int(n) => *n as f64,
                Value::Float(f) => *f,
                Value::Bool(b) => {
                    if *b {
                        1.0
                    } else {
                        0.0
                    }
                }
                _ => unreachable!(),
            };
            let y = match b {
                Value::Int(n) => *n as f64,
                Value::Float(f) => *f,
                Value::Bool(b) => {
                    if *b {
                        1.0
                    } else {
                        0.0
                    }
                }
                _ => unreachable!(),
            };
            Some(Value::Float(x + y))
        }
        _ => {
            let a_txt = matches!(a, Value::Str(_)) || matches!(a, Value::Map(m) if is_data(jc, m));
            let b_txt = matches!(b, Value::Str(_)) || matches!(b, Value::Map(m) if is_data(jc, m));
            if a_txt && b_txt {
                if matches!(a, Value::Str(s) if s.is_empty()) {
                    return Some(b.clone());
                }
                if matches!(b, Value::Str(s) if s.is_empty()) {
                    return Some(a.clone());
                }
                return merge_piece_runs(jc, &[a.clone(), b.clone()]);
            }
            None
        }
    }
}

fn fast_sub(a: &Value, b: &Value) -> Option<Value> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => Some(match x.checked_sub(*y) {
            Some(n) => Value::Int(n),
            None => Value::Float(*x as f64 - *y as f64),
        }),
        (Value::Int(_) | Value::Float(_) | Value::Bool(_), Value::Int(_) | Value::Float(_) | Value::Bool(_)) => {
            let x = match a {
                Value::Int(n) => *n as f64,
                Value::Float(f) => *f,
                Value::Bool(b) => {
                    if *b {
                        1.0
                    } else {
                        0.0
                    }
                }
                _ => unreachable!(),
            };
            let y = match b {
                Value::Int(n) => *n as f64,
                Value::Float(f) => *f,
                Value::Bool(b) => {
                    if *b {
                        1.0
                    } else {
                        0.0
                    }
                }
                _ => unreachable!(),
            };
            Some(Value::Float(x - y))
        }
        _ => None,
    }
}

fn fast_test(jc: &JinjaClasses, args: &[Value]) -> Option<bool> {
    let Value::Str(name) = args.first()? else {
        return None;
    };
    let v = args.get(1).unwrap_or(&Value::Undef);
    let is_v_data = matches!(v, Value::Map(m) if is_data(jc, m));
    if args.len() == 2 {
        return match &**name {
            "string" => Some(is_v_data || matches!(v, Value::Str(_))),
            "mapping" => Some(!is_v_data && matches!(v, Value::Map(_))),
            "iterable" => Some(is_v_data || matches!(v, Value::Str(_) | Value::List(_) | Value::Map(_) | Value::Undef)),
            "sequence" => Some(is_v_data || matches!(v, Value::Str(_) | Value::List(_) | Value::Map(_))),
            "defined" => Some(!matches!(v, Value::Undef)),
            "undefined" => Some(matches!(v, Value::Undef)),
            "none" => Some(matches!(v, Value::None)),
            "boolean" => Some(matches!(v, Value::Bool(_))),
            "true" => Some(matches!(v, Value::Bool(true))),
            "false" => Some(matches!(v, Value::Bool(false))),
            "number" => Some(matches!(v, Value::Int(_) | Value::Float(_) | Value::Bool(_))),
            "integer" => Some(matches!(v, Value::Int(_))),
            "float" => Some(matches!(v, Value::Float(f) if f.is_finite())),
            "callable" => Some(v.is_callable()),
            "truthy" => fast_t(jc, v),
            "falsy" => fast_t(jc, v).map(|b| !b),
            _ => None,
        };
    }
    if args.len() == 3 {
        let a0 = &args[2];
        return match &**name {
            "eq" | "==" | "equalto" => fast_eq(jc, v, a0, 0),
            "ne" | "!=" => fast_eq(jc, v, a0, 0).map(|b| !b),
            "sameas" => {
                if is_v_data || matches!(a0, Value::Map(m) if is_data(jc, m)) {
                    None
                } else {
                    Some(crate::jsvalue::strict_eq(v, a0))
                }
            }
            "in" => fast_has(jc, v, a0),
            _ => None,
        };
    }
    None
}

fn fast_iter(jc: &JinjaClasses, v: &Value) -> Option<Value> {
    match v {
        Value::Undef => Some(Value::list(vec![])),
        Value::List(_) => Some(v.clone()),
        Value::Map(m) if !is_data(jc, m) => Some(fast_dict_keys(jc, m)),
        _ => None,
    }
}

fn fast_str(jc: &JinjaClasses, v: &Value) -> Option<Value> {
    match v {
        Value::Str(_) => Some(v.clone()),
        Value::Map(m) if is_data(jc, m) => Some(v.clone()),
        Value::Undef => Some(Value::str("")),
        Value::None => Some(Value::str("None")),
        Value::Bool(b) => Some(Value::str(if *b { "True" } else { "False" })),
        Value::Int(n) => Some(Value::string(n.to_string())),
        _ => None,
    }
}

fn fast_concat(jc: &JinjaClasses, args: &[Value]) -> Option<Value> {
    let mut any_data = false;
    let mut total_len = 0usize;
    for p in args {
        match p {
            Value::Str(s) => total_len += s.len(),
            Value::Map(m) if is_data(jc, m) => any_data = true,
            Value::Undef => {}
            Value::None => total_len += 4,
            Value::Bool(b) => total_len += if *b { 4 } else { 5 },
            Value::Int(_) => total_len += 8,
            _ => return None,
        }
    }
    if !any_data {
        let mut buf = String::with_capacity(total_len);
        for p in args {
            match p {
                Value::Str(s) => buf.push_str(s),
                Value::Undef => {}
                Value::None => buf.push_str("None"),
                Value::Bool(b) => buf.push_str(if *b { "True" } else { "False" }),
                Value::Int(n) => {
                    use std::fmt::Write;
                    let _ = write!(&mut buf, "{n}");
                }
                _ => unreachable!(),
            }
        }
        return Some(Value::string(buf));
    }
    // Convert any scalar parts to strings, then coalesce runs natively.
    let mut converted: Vec<Value> = Vec::with_capacity(args.len());
    for p in args {
        converted.push(fast_str(jc, p)?);
    }
    merge_piece_runs(jc, &converted)
}

fn fast_join(jc: &JinjaClasses, out: &Value) -> Option<Value> {
    let Value::List(list) = out else { return None };
    let items = list.read();
    let mut any_data = false;
    let mut total_len = 0usize;
    for item in items.iter() {
        match item {
            Value::Str(s) => total_len += s.len(),
            Value::Undef => {}
            Value::Map(m) if is_data(jc, m) => any_data = true,
            _ => return None,
        }
    }
    if !any_data {
        let mut buf = String::with_capacity(total_len);
        for item in items.iter() {
            if let Value::Str(s) = item {
                buf.push_str(s);
            }
        }
        return Some(Value::string(buf));
    }
    merge_piece_runs(jc, &items)
}

fn fast_len(jc: &JinjaClasses, v: &Value) -> Option<i64> {
    Some(match v {
        Value::Undef => 0,
        Value::Str(s) => s.char_count() as i64,
        Value::List(l) => l.read().len() as i64,
        Value::Map(m) => {
            if is_data(jc, m) {
                data_text(m)?.chars().count() as i64
            } else {
                m.read().len() as i64
            }
        }
        Value::Coll(c) => c.read().len() as i64,
        _ => return None,
    })
}

fn fast_kw(jc: &JinjaClasses, args: &[Value]) -> Option<Value> {
    let Value::Map(named) = args.first()? else {
        return None;
    };
    let more = args.get(1);
    if matches!(more, None | Some(Value::Undef)) {
        let mut map = named.read().clone();
        map.insert(Rc::from("__kw"), Value::Bool(true));
        return Some(Value::map(map));
    }
    let Value::Map(more_m) = more? else { return None };
    let mut map = named.read().clone();
    for (k, v) in more_m.read().iter() {
        map.insert(k.clone(), v.clone());
    }
    map.insert(Rc::from("__kw"), Value::Bool(true));
    if is_data_dict(jc, more_m) {
        Some(Value::Map(Rc::new(Obj::instance(map, jc.data_dict.clone()))))
    } else {
        Some(Value::map(map))
    }
}

fn fast_namespace(jc: &JinjaClasses, args: &[Value]) -> Option<Value> {
    if args.is_empty() {
        return Some(Value::Map(Rc::new(Obj::instance(Map::default(), jc.namespace.clone()))));
    }
    if args.len() == 1
        && let Value::Map(m) = &args[0]
        && !is_data(jc, m)
        && matches!(m.read().get("__kw"), Some(Value::Bool(true)))
    {
        let mut map = m.read().clone();
        map.shift_remove("__kw");
        return Some(Value::Map(Rc::new(Obj::instance(map, jc.namespace.clone()))));
    }
    None
}

fn fast_loop(jc: &JinjaClasses, args: &[Value]) -> Option<Value> {
    let Value::List(items) = args.first()? else {
        return None;
    };
    let len = items.read().len() as i64;
    let depth0 = match args.get(1) {
        Some(Value::Int(n)) => *n,
        None | Some(Value::Undef) => 0,
        _ => return None,
    };
    let mut map = Map::default();
    map.insert(Rc::from("items"), args[0].clone());
    map.insert(Rc::from("length"), Value::Int(len));
    map.insert(Rc::from("index0"), Value::Int(0));
    map.insert(Rc::from("depth0"), Value::Int(depth0));
    map.insert(Rc::from("last_changed"), Value::Undef);
    map.insert(Rc::from("has_changed"), Value::Bool(false));
    Some(Value::Map(Rc::new(Obj::instance(map, jc.loop_cls.clone()))))
}

fn fast_dict(jc: &JinjaClasses, args: &[Value]) -> Option<Value> {
    if args.len() == 2
        && let (Value::Map(src), Value::Map(kw)) = (&args[0], &args[1])
        && !is_data(jc, src)
        && !is_data(jc, kw)
        && matches!(kw.read().get("__kw"), Some(Value::Bool(true)))
    {
        let mut map = src.read().clone();
        for (k, v) in kw.read().iter() {
            if &**k != "__kw" {
                map.insert(k.clone(), v.clone());
            }
        }
        if is_data_dict(jc, src) || is_data_dict(jc, kw) {
            return Some(Value::Map(Rc::new(Obj::instance(map, jc.data_dict.clone()))));
        }
        return Some(Value::map(map));
    }
    None
}

fn fast_slice(args: &[Value]) -> Option<Value> {
    let Value::List(list) = args.first()? else {
        return None;
    };
    let step = args.get(3).unwrap_or(&Value::Undef);
    if !matches!(step, Value::Undef | Value::None | Value::Int(1)) {
        return None;
    }
    let items = list.read();
    let n = items.len() as i64;
    let lo = match args.get(1) {
        None | Some(Value::Undef | Value::None) => 0i64,
        Some(Value::Int(a)) => (if *a < 0 { *a + n } else { *a }).clamp(0, n),
        _ => return None,
    };
    let hi = match args.get(2) {
        None | Some(Value::Undef | Value::None) => n,
        Some(Value::Int(b)) => (if *b < 0 { *b + n } else { *b }).clamp(0, n),
        _ => return None,
    };
    if lo >= hi {
        return Some(Value::list(vec![]));
    }
    Some(Value::list(items[lo as usize..hi as usize].to_vec()))
}

fn fast_neg(v: &Value) -> Option<Value> {
    match v {
        Value::Int(n) => Some(n.checked_neg().map_or_else(|| Value::Float(-(*n as f64)), Value::Int)),
        Value::Float(f) => Some(Value::Float(-*f)),
        Value::Bool(b) => Some(Value::Int(if *b { -1 } else { 0 })),
        _ => None,
    }
}

fn fast_unpack(jc: &JinjaClasses, args: &[Value]) -> Option<Value> {
    if args.len() < 2 {
        return None;
    }
    let Value::Int(n) = args[1] else { return None };
    if n < 0 {
        return None;
    }
    let items = fast_iter(jc, &args[0])?;
    let Value::List(l) = &items else { return None };
    if l.read().len() as i64 != n {
        return None;
    }
    Some(items)
}

fn fast_filter(jc: &JinjaClasses, args: &[Value]) -> Option<Value> {
    let Value::Str(name) = args.first()? else {
        return None;
    };
    let v = args.get(1)?;
    match &**name {
        "length" | "count" => fast_len(jc, v).map(Value::Int),
        "safe" => Some(v.clone()),
        "string" => fast_str(jc, v),
        "join" if args.len() <= 3 => {
            let sep = args.get(2).unwrap_or(&Value::Undef);
            let sep_val = if matches!(sep, Value::Undef) {
                Value::str("")
            } else if matches!(sep, Value::Str(_)) || matches!(sep, Value::Map(m) if is_data(jc, m)) {
                sep.clone()
            } else {
                return None;
            };
            let iter_val = fast_iter(jc, v)?;
            let Value::List(list) = iter_val else { return None };
            let xs = list.read();
            let n = xs.len();
            if n == 0 {
                return Some(Value::str(""));
            }
            if n == 1 {
                let x = &xs[0];
                if let Value::Str(_) = x {
                    return Some(x.clone());
                }
                if let Value::Map(m) = x
                    && is_data(jc, m)
                {
                    let empty = matches!(m.read().get("pieces"), Some(Value::List(ps)) if ps.read().is_empty());
                    return Some(if empty { Value::str("") } else { x.clone() });
                }
                return fast_str(jc, x);
            }
            let mut any_data = matches!(&sep_val, Value::Map(m) if is_data(jc, m));
            let mut total_len = 0usize;
            let sep_len = match &sep_val {
                Value::Str(s) => s.len(),
                _ => 0,
            };
            let mut converted: Vec<Value> = Vec::with_capacity(n);
            for x in xs.iter() {
                match x {
                    Value::Str(s) => {
                        total_len += s.len();
                        converted.push(x.clone());
                    }
                    Value::Map(m) if is_data(jc, m) => {
                        any_data = true;
                        converted.push(x.clone());
                    }
                    _ => {
                        let s = fast_str(jc, x)?;
                        if let Value::Str(st) = &s {
                            total_len += st.len();
                        }
                        converted.push(s);
                    }
                }
            }
            if !any_data {
                let Value::Str(sep_s) = &sep_val else { unreachable!() };
                let mut buf = String::with_capacity(total_len + sep_len * (n - 1));
                for (i, item) in converted.iter().enumerate() {
                    if i > 0 {
                        buf.push_str(sep_s);
                    }
                    if let Value::Str(s) = item {
                        buf.push_str(s);
                    }
                }
                return Some(Value::string(buf));
            }
            let sep_empty = matches!(&sep_val, Value::Str(s) if s.is_empty());
            let mut joined = Vec::with_capacity(if sep_empty { n } else { 2 * n - 1 });
            for (i, item) in converted.into_iter().enumerate() {
                if i > 0 && !sep_empty {
                    joined.push(sep_val.clone());
                }
                joined.push(item);
            }
            merge_piece_runs(jc, &joined)
        }
        _ => None,
    }
}

fn fast_data(jc: &JinjaClasses, v: &Value, own_keys: bool, depth: u8) -> Option<Value> {
    if depth > 64 {
        return None;
    }
    match v {
        Value::Str(s) => Some(mk_single_data(jc, s.to_rc())),
        Value::List(l) => {
            let l = l.read();
            let mut out = Vec::with_capacity(l.len());
            for item in l.iter() {
                out.push(fast_data(jc, item, own_keys, depth + 1)?);
            }
            Some(Value::list(out))
        }
        Value::Map(m) => {
            if is_data(jc, m) {
                return Some(v.clone());
            }
            let r = m.read();
            let mut map = Map::with_capacity_and_hasher(r.len(), Default::default());
            for (k, val) in r.iter() {
                map.insert(k.clone(), fast_data(jc, val, own_keys, depth + 1)?);
            }
            if own_keys {
                Some(Value::map(map))
            } else {
                Some(Value::Map(Rc::new(Obj::instance(map, jc.data_dict.clone()))))
            }
        }
        _ => Some(v.clone()),
    }
}

impl Interp<'_> {
    /// Register `views/common/jinja.tsx`'s classes and slow-path functions, returning an object of
    /// native `FastNative`-backed helpers for `J`.
    pub(crate) fn jinja_register(&mut self, args: Vec<Value>) -> RResult<Value> {
        let cls = |i: usize| -> RResult<Rc<Class>> {
            match args.get(i) {
                Some(Value::Class(c)) => Ok(c.clone()),
                _ => Err("TypeError: __jinjaRuntime expects class constructors".into()),
            }
        };
        let fn_at = |i: usize| -> RResult<Value> {
            args.get(i)
                .cloned()
                .ok_or_else(|| "TypeError: __jinjaRuntime expects fallback helpers".to_string())
        };
        let data = cls(0)?;
        let data_dict = cls(1)?;
        let namespace = cls(2)?;
        let loop_cls = cls(3)?;
        let cycler = cls(4)?;
        let joiner = cls(5)?;
        let jc = JinjaClasses {
            data_brand: data.brand(),
            data_dict_brand: data_dict.brand(),
            namespace_brand: namespace.brand(),
            loop_brand: loop_cls.brand(),
            cycler_brand: cycler.brand(),
            joiner_brand: joiner.brand(),
            data,
            data_dict,
            namespace,
            loop_cls,
            attr_slow: fn_at(6)?,
            item_slow: fn_at(7)?,
            iter_slow: fn_at(8)?,
            test_slow: fn_at(9)?,
            str_slow: fn_at(10)?,
            concat_slow: fn_at(11)?,
            join_slow: fn_at(12)?,
            add_slow: fn_at(13)?,
            namespace_slow: fn_at(14)?,
            dict_slow: fn_at(15)?,
            slice_slow: fn_at(16)?,
            filter_slow: fn_at(17)?,
            neg_slow: fn_at(18)?,
            unpack_slow: fn_at(19)?,
        };
        self.jinja = Some(Rc::new(jc));
        let mut out = Map::default();
        for (prop, native) in [
            ("t", "\0jinja_t"),
            ("eq", "\0jinja_eq"),
            ("attr", "\0jinja_attr"),
            ("item", "\0jinja_item"),
            ("has", "\0jinja_has"),
            ("add", "\0jinja_add"),
            ("sub", "\0jinja_sub"),
            ("lt", "\0jinja_lt"),
            ("le", "\0jinja_le"),
            ("gt", "\0jinja_gt"),
            ("ge", "\0jinja_ge"),
            ("test", "\0jinja_test"),
            ("setattr", "\0jinja_setattr"),
            ("iter", "\0jinja_iter"),
            ("str", "\0jinja_str"),
            ("concat", "\0jinja_concat"),
            ("join", "\0jinja_join"),
            ("call", "\0jinja_call"),
            ("len", "\0jinja_len"),
            ("kw", "\0jinja_kw"),
            ("namespace", "\0jinja_namespace"),
            ("loop", "\0jinja_loop"),
            ("dict", "\0jinja_dict"),
            ("slice", "\0jinja_slice"),
            ("neg", "\0jinja_neg"),
            ("filter", "\0jinja_filter"),
            ("unpack", "\0jinja_unpack"),
            ("data", "\0jinja_data"),
        ] {
            out.insert(Rc::from(prop), Value::Native(Rc::<str>::from(native).into()));
        }
        Ok(Value::map(out))
    }

    /// Execute a `FastNative::Jinja*` directly on `self.reg_stack` with zero frame push.
    /// Returns `true` when completed, `false` to fall back to `jinja_builtin` / direct dispatch.
    pub(crate) fn exec_jinja_fast(
        &mut self,
        native: FastNative,
        base: usize,
        dst: u16,
        arg_start: usize,
        argc: usize,
    ) -> bool {
        let Some(jc) = self.jinja.as_ref() else {
            return false;
        };
        let args = &self.reg_stack[arg_start..arg_start + argc];
        let res = match native {
            FastNative::JinjaT => fast_t(jc, args.first().unwrap_or(&Value::Undef)).map(Value::Bool),
            FastNative::JinjaEq => fast_eq(
                jc,
                args.first().unwrap_or(&Value::Undef),
                args.get(1).unwrap_or(&Value::Undef),
                0,
            )
            .map(Value::Bool),
            FastNative::JinjaAttr => {
                if argc >= 2 {
                    fast_attr(jc, &args[0], &args[1])
                } else {
                    None
                }
            }
            FastNative::JinjaItem => {
                if argc >= 2 {
                    fast_item(jc, &args[0], &args[1])
                } else {
                    None
                }
            }
            FastNative::JinjaHas => {
                if argc >= 2 {
                    fast_has(jc, &args[0], &args[1]).map(Value::Bool)
                } else {
                    None
                }
            }
            FastNative::JinjaAdd => {
                if argc >= 2 {
                    fast_add(jc, &args[0], &args[1])
                } else {
                    None
                }
            }
            FastNative::JinjaSub => {
                if argc >= 2 {
                    fast_sub(&args[0], &args[1])
                } else {
                    None
                }
            }
            FastNative::JinjaLt => {
                if argc >= 2 {
                    fast_order(jc, &args[0], &args[1]).map(|c| Value::Bool(c < 0))
                } else {
                    None
                }
            }
            FastNative::JinjaLe => {
                if argc >= 2 {
                    fast_order(jc, &args[0], &args[1]).map(|c| Value::Bool(c <= 0))
                } else {
                    None
                }
            }
            FastNative::JinjaGt => {
                if argc >= 2 {
                    fast_order(jc, &args[0], &args[1]).map(|c| Value::Bool(c > 0))
                } else {
                    None
                }
            }
            FastNative::JinjaGe => {
                if argc >= 2 {
                    fast_order(jc, &args[0], &args[1]).map(|c| Value::Bool(c >= 0))
                } else {
                    None
                }
            }
            FastNative::JinjaTest => fast_test(jc, args).map(Value::Bool),
            FastNative::JinjaSetAttr => {
                if argc >= 3
                    && let (Value::Map(m), Value::Str(k)) = (&args[0], &args[1])
                    && has_brand(m, jc.namespace_brand)
                    && let Ok(mut w) = m.write()
                {
                    w.insert(k.to_rc(), args[2].clone());
                    Some(Value::Undef)
                } else {
                    None
                }
            }
            FastNative::JinjaIter => fast_iter(jc, args.first().unwrap_or(&Value::Undef)),
            FastNative::JinjaStr => fast_str(jc, args.first().unwrap_or(&Value::Undef)),
            FastNative::JinjaConcat => fast_concat(jc, args),
            FastNative::JinjaJoin => {
                if argc >= 1 {
                    fast_join(jc, &args[0])
                } else {
                    None
                }
            }
            FastNative::JinjaCall => {
                if let Some(Value::Bound(b)) = args.first()
                    && b.2.len() == 1
                    && let (Value::Native(n), Value::Map(m)) = (&b.0, &b.2[0])
                {
                    match &**n {
                        "\0jinja_dict_get" => fast_dict_get(jc, m, args.get(1).unwrap_or(&Value::Undef), args.get(2)),
                        "\0jinja_dict_items" => Some(fast_dict_items(jc, m)),
                        "\0jinja_dict_keys" => Some(fast_dict_keys(jc, m)),
                        "\0jinja_dict_values" => Some(fast_dict_values(m)),
                        _ => None,
                    }
                } else {
                    None
                }
            }
            FastNative::JinjaLen => fast_len(jc, args.first().unwrap_or(&Value::Undef)).map(Value::Int),
            FastNative::JinjaKw => fast_kw(jc, args),
            FastNative::JinjaNamespace => fast_namespace(jc, args),
            FastNative::JinjaLoop => fast_loop(jc, args),
            FastNative::JinjaDict => fast_dict(jc, args),
            FastNative::JinjaSlice => fast_slice(args),
            FastNative::JinjaNeg => args.first().and_then(fast_neg),
            FastNative::JinjaFilter => fast_filter(jc, args),
            FastNative::JinjaUnpack => fast_unpack(jc, args),
            FastNative::JinjaData => {
                let own_keys = matches!(args.get(1), Some(Value::Bool(true)));
                fast_data(jc, args.first().unwrap_or(&Value::Undef), own_keys, 0)
            }
            _ => None,
        };
        if let Some(v) = res {
            self.reg_stack[base + dst as usize] = v;
            true
        } else {
            false
        }
    }

    /// Fallback dispatch when a `"\0jinja.*"` native is called outside `exec_jinja_fast` or
    /// hits a cold/error path.
    pub(crate) fn jinja_builtin(&mut self, name: &str, args: Vec<Value>) -> RResult<Value> {
        let Some(jc) = self.jinja.clone() else {
            return Err(format!("ReferenceError: {name} is not initialized"));
        };
        match name {
            "\0jinja_dict_get" => {
                let Some(Value::Map(m)) = args.first() else {
                    return Err("TypeError: dict.get called on non-dict".into());
                };
                Ok(fast_dict_get(&jc, m, args.get(1).unwrap_or(&Value::Undef), args.get(2)).unwrap_or(Value::None))
            }
            "\0jinja_dict_items" => {
                let Some(Value::Map(m)) = args.first() else {
                    return Err("TypeError: dict.items called on non-dict".into());
                };
                Ok(fast_dict_items(&jc, m))
            }
            "\0jinja_dict_keys" => {
                let Some(Value::Map(m)) = args.first() else {
                    return Err("TypeError: dict.keys called on non-dict".into());
                };
                Ok(fast_dict_keys(&jc, m))
            }
            "\0jinja_dict_values" => {
                let Some(Value::Map(m)) = args.first() else {
                    return Err("TypeError: dict.values called on non-dict".into());
                };
                Ok(fast_dict_values(m))
            }
            "\0jinja_t" => Ok(Value::Bool(
                fast_t(&jc, args.first().unwrap_or(&Value::Undef)).unwrap_or(true),
            )),
            "\0jinja_eq" => Ok(Value::Bool(
                fast_eq(
                    &jc,
                    args.first().unwrap_or(&Value::Undef),
                    args.get(1).unwrap_or(&Value::Undef),
                    0,
                )
                .unwrap_or(false),
            )),
            "\0jinja_attr" => {
                if args.len() >= 2
                    && let Some(v) = fast_attr(&jc, &args[0], &args[1])
                {
                    return Ok(v);
                }
                self.call_value(&jc.attr_slow, args)
            }
            "\0jinja_item" => {
                if args.len() >= 2
                    && let Some(v) = fast_item(&jc, &args[0], &args[1])
                {
                    return Ok(v);
                }
                self.call_value(&jc.item_slow, args)
            }
            "\0jinja_has" => {
                let a = args.first().unwrap_or(&Value::Undef);
                let b = args.get(1).unwrap_or(&Value::Undef);
                if let Some(res) = fast_has(&jc, a, b) {
                    return Ok(Value::Bool(res));
                }
                if unwrap_str(&jc, b).is_some() {
                    return Err("TypeError: 'in <string>' requires string as left operand".into());
                }
                if let Value::Coll(c) = b {
                    let c = c.read();
                    for (k, _) in c.iter() {
                        if fast_eq(&jc, k, a, 0).unwrap_or(false) {
                            return Ok(Value::Bool(true));
                        }
                    }
                    return Ok(Value::Bool(false));
                }
                Err("TypeError: argument is not iterable".into())
            }
            "\0jinja_add" => {
                if args.len() >= 2
                    && let Some(v) = fast_add(&jc, &args[0], &args[1])
                {
                    return Ok(v);
                }
                self.call_value(&jc.add_slow, args)
            }
            "\0jinja_sub" => {
                let a = args.first().unwrap_or(&Value::Undef);
                let b = args.get(1).unwrap_or(&Value::Undef);
                if let Some(v) = fast_sub(a, b) {
                    return Ok(v);
                }
                if matches!(a, Value::Undef) || matches!(b, Value::Undef) {
                    return Err("TypeError: UndefinedError: value is undefined".into());
                }
                Err("TypeError: unsupported operand type(s)".into())
            }
            "\0jinja_lt" | "\0jinja_le" | "\0jinja_gt" | "\0jinja_ge" => {
                let a = args.first().unwrap_or(&Value::Undef);
                let b = args.get(1).unwrap_or(&Value::Undef);
                let cmp = Self::jinja_order(&jc, a, b)?;
                Ok(Value::Bool(match name {
                    "\0jinja_lt" => cmp < 0,
                    "\0jinja_le" => cmp <= 0,
                    "\0jinja_gt" => cmp > 0,
                    _ => cmp >= 0,
                }))
            }
            "\0jinja_test" => {
                if let Some(b) = fast_test(&jc, &args) {
                    return Ok(Value::Bool(b));
                }
                self.call_value(&jc.test_slow, args)
            }
            "\0jinja_setattr" => {
                let ns = args.first().unwrap_or(&Value::Undef);
                let k = args.get(1).unwrap_or(&Value::Undef);
                let v = args.get(2).cloned().unwrap_or(Value::Undef);
                if let Value::Map(m) = ns
                    && has_brand(m, jc.namespace_brand)
                {
                    let key = crate::jsvalue::to_string(k);
                    m.write()?.insert(Rc::from(key), v);
                    return Ok(Value::Undef);
                }
                Err("TypeError: TemplateRuntimeError: cannot assign attribute on a non-namespace object".into())
            }
            "\0jinja_iter" => {
                if let Some(v) = fast_iter(&jc, args.first().unwrap_or(&Value::Undef)) {
                    return Ok(v);
                }
                self.call_value(&jc.iter_slow, args)
            }
            "\0jinja_str" => {
                if let Some(v) = fast_str(&jc, args.first().unwrap_or(&Value::Undef)) {
                    return Ok(v);
                }
                self.call_value(&jc.str_slow, args)
            }
            "\0jinja_concat" => {
                if let Some(v) = fast_concat(&jc, &args) {
                    return Ok(v);
                }
                self.call_value(&jc.concat_slow, args)
            }
            "\0jinja_join" => {
                if !args.is_empty()
                    && let Some(v) = fast_join(&jc, &args[0])
                {
                    return Ok(v);
                }
                self.call_value(&jc.join_slow, args)
            }
            "\0jinja_call" => {
                let Some(f) = args.first().cloned() else {
                    return Err("TypeError: UndefinedError: value is undefined and cannot be called".into());
                };
                if !f.is_callable() {
                    return Err(if matches!(f, Value::Undef) {
                        "TypeError: UndefinedError: value is undefined and cannot be called".into()
                    } else {
                        "TypeError: object is not callable".into()
                    });
                }
                self.call_value(&f, args[1..].to_vec())
            }
            "\0jinja_len" => {
                if let Some(n) = fast_len(&jc, args.first().unwrap_or(&Value::Undef)) {
                    return Ok(Value::Int(n));
                }
                Err("TypeError: object has no len()".into())
            }
            "\0jinja_kw" => {
                if let Some(v) = fast_kw(&jc, &args) {
                    return Ok(v);
                }
                let mut map = Map::default();
                if let Some(Value::Map(named)) = args.first() {
                    map = named.read().clone();
                }
                if let Some(Value::Map(more)) = args.get(1) {
                    for (k, v) in more.read().iter() {
                        map.insert(k.clone(), v.clone());
                    }
                    map.insert(Rc::from("__kw"), Value::Bool(true));
                    if is_data_dict(&jc, more) {
                        return Ok(Value::Map(Rc::new(Obj::instance(map, jc.data_dict.clone()))));
                    }
                    return Ok(Value::map(map));
                }
                map.insert(Rc::from("__kw"), Value::Bool(true));
                Ok(Value::map(map))
            }
            "\0jinja_namespace" => {
                if let Some(v) = fast_namespace(&jc, &args) {
                    return Ok(v);
                }
                self.call_value(&jc.namespace_slow, args)
            }
            "\0jinja_loop" => {
                if let Some(v) = fast_loop(&jc, &args) {
                    return Ok(v);
                }
                let mut map = Map::default();
                let items = args.first().cloned().unwrap_or(Value::list(vec![]));
                let len = match &items {
                    Value::List(l) => l.read().len() as i64,
                    _ => 0,
                };
                map.insert(Rc::from("items"), items);
                map.insert(Rc::from("length"), Value::Int(len));
                map.insert(Rc::from("index0"), Value::Int(0));
                map.insert(Rc::from("depth0"), Value::Int(0));
                map.insert(Rc::from("last_changed"), Value::Undef);
                map.insert(Rc::from("has_changed"), Value::Bool(false));
                Ok(Value::Map(Rc::new(Obj::instance(map, jc.loop_cls.clone()))))
            }
            "\0jinja_dict" => {
                if let Some(v) = fast_dict(&jc, &args) {
                    return Ok(v);
                }
                self.call_value(&jc.dict_slow, args)
            }
            "\0jinja_slice" => {
                if let Some(v) = fast_slice(&args) {
                    return Ok(v);
                }
                self.call_value(&jc.slice_slow, args)
            }
            "\0jinja_neg" => {
                if let Some(v) = args.first().and_then(fast_neg) {
                    return Ok(v);
                }
                self.call_value(&jc.neg_slow, args)
            }
            "\0jinja_filter" => {
                if let Some(v) = fast_filter(&jc, &args) {
                    return Ok(v);
                }
                self.call_value(&jc.filter_slow, args)
            }
            "\0jinja_unpack" => {
                if let Some(v) = fast_unpack(&jc, &args) {
                    return Ok(v);
                }
                self.call_value(&jc.unpack_slow, args)
            }
            "\0jinja_data" => {
                let own_keys = matches!(args.get(1), Some(Value::Bool(true)));
                Ok(fast_data(&jc, args.first().unwrap_or(&Value::Undef), own_keys, 0)
                    .unwrap_or_else(|| args.first().cloned().unwrap_or(Value::Undef)))
            }
            _ => Err(format!("ReferenceError: unknown jinja builtin {name}")),
        }
    }

    fn jinja_order(jc: &JinjaClasses, a: &Value, b: &Value) -> RResult<i8> {
        if let Some(c) = fast_order(jc, a, b) {
            return Ok(c);
        }
        if matches!(a, Value::Undef) || matches!(b, Value::Undef) {
            return Err("TypeError: UndefinedError: value is undefined".into());
        }
        if let (Value::List(la), Value::List(lb)) = (a, b) {
            let la = la.read();
            let lb = lb.read();
            for (x, y) in la.iter().zip(lb.iter()) {
                let c = Self::jinja_order(jc, x, y)?;
                if c != 0 {
                    return Ok(c);
                }
            }
            return Ok(la.len().cmp(&lb.len()) as i8);
        }
        Err("TypeError: '<' not supported between these values".into())
    }

    /// Fast inline path for fused `J.call(J.attr(obj, "get"), key [, def])` once IC verified `J`.
    #[inline]
    pub(crate) fn exec_jinja_dict_get_fast(
        &mut self,
        base: usize,
        dst: u16,
        obj_reg: u16,
        key_reg: u16,
        def_reg: u16,
    ) -> bool {
        let Some(jc) = self.jinja.as_ref() else {
            return false;
        };
        let obj = &self.reg_stack[base + obj_reg as usize];
        let Value::Map(m) = obj else {
            return false;
        };
        if let Some(cls) = m.class() {
            let b = cls.brand();
            if b == jc.data_brand
                || b == jc.namespace_brand
                || b == jc.loop_brand
                || b == jc.cycler_brand
                || b == jc.joiner_brand
            {
                return false;
            }
        }
        let key = &self.reg_stack[base + key_reg as usize];
        let def = if def_reg == u16::MAX {
            None
        } else {
            Some(&self.reg_stack[base + def_reg as usize])
        };
        if let Some(v) = fast_dict_get(jc, m, key, def) {
            self.reg_stack[base + dst as usize] = v;
            true
        } else {
            false
        }
    }

    /// Try O(1) in-place append (or pop-last + append) on a uniquely-owned `Namespace` list.
    #[inline]
    pub(crate) fn try_jinja_ns_append_in_place(
        &mut self,
        base: usize,
        dst: u16,
        ns_reg: u16,
        key: &str,
        rhs_reg: u16,
        replace_last: u8,
    ) -> RResult<bool> {
        let Some(jc) = self.jinja.as_ref() else {
            return Ok(false);
        };
        let (Value::Map(ns_m), Value::List(rhs_l)) = (
            &self.reg_stack[base + ns_reg as usize],
            &self.reg_stack[base + rhs_reg as usize],
        ) else {
            return Ok(false);
        };
        if !has_brand(ns_m, jc.namespace_brand) || ns_m.is_frozen() {
            return Ok(false);
        }
        let can_in_place = {
            let r = ns_m.read();
            matches!(r.get(key), Some(Value::List(la)) if Rc::strong_count(la) == 1 && !la.is_frozen() && !Rc::ptr_eq(la, rhs_l))
        };
        if !can_in_place {
            return Ok(false);
        }
        let r = ns_m.read();
        if let Some(Value::List(la)) = r.get(key) {
            let mut w = la.write()?;
            if replace_last != 0 && !w.is_empty() {
                w.pop();
            }
            let rhs_r = rhs_l.read();
            w.extend(rhs_r.iter().cloned());
        }
        drop(r);
        self.reg_stack[base + dst as usize] = Value::Undef;
        Ok(true)
    }
}
