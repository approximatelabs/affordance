//! Native fast paths for the converted Jinja runtime (`views/common/jinja.tsx`).
//!
//! Converted HuggingFace chat templates call `J.t`, `J.attr`, `J.eq`, `J.call`, `J.test`,
//! `J.setattr`, `J.add`, `J.iter`, `J.has`, `J.join`, etc. tens of thousands of times per turn.
//! Registering the `jinja.tsx` classes once on module init lets the register VM execute the hot
//! cases directly on registers with zero JS call frames while preserving exact `Data`/`DataDict`
//! provenance semantics and falling back to the JS helpers for cold or error paths.
use crate::interp::{Interp, RResult};
use crate::regvm::FastNative;
use crate::value::{Class, ClassBrand, JsonFormat, Map, Obj, Value, map_with_room};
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
    pub args_slow: Value,
    pub deep_sort_slow: Value,
    names: Names,
}

/// The names of the properties these helpers write, one string for every object they make.
#[derive(Clone)]
struct Names {
    kw: Rc<str>,
    items: Rc<str>,
    length: Rc<str>,
    index0: Rc<str>,
    depth0: Rc<str>,
    last_changed: Rc<str>,
    has_changed: Rc<str>,
    pieces: Rc<str>,
    text: Rc<str>,
}

impl Names {
    fn new() -> Names {
        Names {
            kw: "__kw".into(),
            items: "items".into(),
            length: "length".into(),
            index0: "index0".into(),
            depth0: "depth0".into(),
            last_changed: "last_changed".into(),
            has_changed: "has_changed".into(),
            pieces: "pieces".into(),
            text: "_text".into(),
        }
    }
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
    let mut map = map_with_room(2);
    map.insert(jc.names.pieces.clone(), Value::list(pieces));
    map.insert(
        jc.names.text.clone(),
        text.map_or(Value::Undef, |s| Value::Str(s.into())),
    );
    Value::Map(Rc::new(Obj::instance(map, jc.data.clone())))
}

/// `isKw`: keyword arguments, an object that `kw` marked.
fn is_kw(jc: &JinjaClasses, v: &Value) -> bool {
    matches!(v, Value::Map(m) if !is_data(jc, m) && matches!(m.read().get(&jc.names.kw), Some(Value::Bool(true))))
}

/// Whether `v` is data all through that holds no text marked as data (`!hasData(v)`), found by a
/// walk of so many levels and values that ends: `v` does not contain itself. `false` for a value
/// past them, whatever it holds.
fn is_plain(jc: &JinjaClasses, v: &Value) -> bool {
    fn walk(jc: &JinjaClasses, v: &Value, levels: usize, left: &mut usize) -> bool {
        let mut enter = |len: usize| {
            *left = left.saturating_sub(len);
            levels > 0 && *left > 0
        };
        match v {
            Value::List(l) => {
                let items = l.read();
                enter(items.len()) && items.iter().all(|x| walk(jc, x, levels - 1, left))
            }
            Value::Map(m) => {
                if is_data(jc, m) || is_data_dict(jc, m) {
                    return false;
                }
                let m = m.read();
                enter(m.len()) && m.values().all(|x| walk(jc, x, levels - 1, left))
            }
            Value::Coll(_) => false,
            _ => true,
        }
    }
    walk(jc, v, 64, &mut (1 << 16))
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
        Value::Float(f) => *f != 0.0,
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
        && let Some(val) = m.read().get(&k)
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
                    return Some(m.read().get(&key).cloned().unwrap_or(Value::Undef));
                }
                if b == jc.loop_brand {
                    return fast_loop_attr(m, &key);
                }
                if b == jc.cycler_brand || b == jc.joiner_brand {
                    return None;
                }
            }
            if !is_dict_method(&key) {
                crate::observe::field(o, &key);
                return Some(m.read().get(&key).cloned().unwrap_or(Value::Undef));
            }
            let method = match &*key {
                "get" => "\0jinja_dict_get",
                "items" => "\0jinja_dict_items",
                "keys" => "\0jinja_dict_keys",
                "values" => "\0jinja_dict_values",
                _ => return None,
            };
            Some(Value::Bound(Rc::new((
                Value::Native(method.into()),
                Value::Undef,
                vec![o.clone()],
            ))))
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
            crate::observe::field(o, &k);
            if let Some(val) = m.read().get(&k) {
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
                Some(m.read().contains_key(&sa))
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
        Value::Float(_) => Some(Value::string(v.to_py_str())),
        Value::List(_) | Value::Map(_) if is_plain(jc, v) => Some(Value::string(v.to_py_str())),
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
    let marked = |more: usize| {
        let named = named.read();
        let mut map = map_with_room(named.len() + more + 1);
        map.extend(named.iter().map(|(k, v)| (k.clone(), v.clone())));
        map
    };
    if matches!(more, None | Some(Value::Undef)) {
        // An object nothing else refers to is marked where it is.
        if Rc::strong_count(named) == 1
            && named.ext().is_none()
            && let Ok(mut map) = named.write()
        {
            map.insert(jc.names.kw.clone(), Value::Bool(true));
            return Some(args[0].clone());
        }
        let mut map = marked(0);
        map.insert(jc.names.kw.clone(), Value::Bool(true));
        return Some(Value::map(map));
    }
    let Value::Map(more_m) = more? else { return None };
    let mut map = marked(more_m.read().len());
    for (k, v) in more_m.read().iter() {
        map.insert(k.clone(), v.clone());
    }
    map.insert(jc.names.kw.clone(), Value::Bool(true));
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
        && is_kw(jc, &args[0])
    {
        // An object nothing else refers to gives its properties away.
        let own = if Rc::strong_count(m) == 1 {
            m.write().ok().map(|mut map| std::mem::take(&mut *map))
        } else {
            None
        };
        let mut map = own.unwrap_or_else(|| m.read().clone());
        map.shift_remove(&jc.names.kw);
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
    let names = &jc.names;
    let mut map = map_with_room(6);
    map.insert(names.items.clone(), args[0].clone());
    map.insert(names.length.clone(), Value::Int(len));
    map.insert(names.index0.clone(), Value::Int(0));
    map.insert(names.depth0.clone(), Value::Int(depth0));
    map.insert(names.last_changed.clone(), Value::Undef);
    map.insert(names.has_changed.clone(), Value::Bool(false));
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

/// `J.args`: a call's arguments as `[positional, keywords]`.
fn fast_args(jc: &JinjaClasses, args: &[Value]) -> Option<Value> {
    let given @ Value::List(list) = args.first()? else {
        return None;
    };
    let items = list.read();
    let split = match items.split_last() {
        Some((named, positional)) if is_kw(jc, named) => {
            vec![Value::list(positional.to_vec()), named.clone()]
        }
        _ => vec![given.clone(), Value::map(Map::default())],
    };
    Some(Value::list(split))
}

/// `J.deep_sort`: a value with every dict's keys in sorted order, at any depth.
fn fast_deep_sort(jc: &JinjaClasses, v: &Value, levels: usize) -> Option<Value> {
    if levels == 0 || crate::observe::active() {
        return None;
    }
    match v {
        Value::List(l) => {
            let sorted: Option<Vec<_>> = l.read().iter().map(|x| fast_deep_sort(jc, x, levels - 1)).collect();
            sorted.map(Value::list)
        }
        Value::Map(m) if !is_data(jc, m) => {
            let read = m.read();
            let mut entries: Vec<_> = read.iter().collect();
            entries.sort_by(|a, b| crate::jsvalue::cmp_strings(a.0, b.0));
            let mut map = map_with_room(entries.len());
            for (k, x) in entries {
                crate::jsvalue::obj_insert(&mut map, k.clone(), fast_deep_sort(jc, x, levels - 1)?);
            }
            Some(if is_data_dict(jc, m) {
                Value::Map(Rc::new(Obj::instance(map, jc.data_dict.clone())))
            } else {
                Value::map(map)
            })
        }
        _ => Some(v.clone()),
    }
}

/// `v | tojson` of a value that holds nothing marked as data, with at most one argument besides.
fn fast_tojson(jc: &JinjaClasses, v: &Value, options: &[Value]) -> Option<Value> {
    if matches!(v, Value::Undef) || options.len() > 1 || !is_plain(jc, v) {
        return None;
    }
    let first = options.first().unwrap_or(&Value::Undef);
    if !is_plain(jc, first) {
        return None;
    }
    let options = match first {
        Value::Map(named) if is_kw(jc, first) => JsonFormat::read(|name| {
            let named = named.read();
            match name {
                "indent" => named.get("indent").cloned(),
                "separators" => named.get("separators").cloned(),
                "ascii" => Some(Value::Bool(matches!(
                    named.get("ensure_ascii"),
                    Some(Value::Bool(true))
                ))),
                "sortKeys" => named.get("sort_keys").cloned(),
                _ => None,
            }
        }),
        indent => JsonFormat::read(|name| (name == "indent").then(|| indent.clone())),
    };
    // (What fails here fails again in the general form, with its message.)
    let text = options.ok()?.text(v).ok()?;
    Some(Value::string(text))
}

/// What Python's `str.strip()` takes off.
fn is_py_space(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t'..='\r'
            | '\x1c'..='\x1f'
            | '\u{85}'
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
    )
}

/// `v | default(d, boolean)`.
fn fast_default(jc: &JinjaClasses, v: &Value, args: &[Value]) -> Option<Value> {
    let (positional, named) = match args.split_last() {
        Some((Value::Map(named), positional)) if is_kw(jc, args.last()?) => (positional, Some(named)),
        _ => (args, None),
    };
    let missing = match v {
        Value::Undef => true,
        v => {
            let loose = match positional.get(1) {
                None | Some(Value::Undef | Value::None) => named.and_then(|m| m.read().get("boolean").cloned()),
                Some(loose) => Some(loose.clone()),
            };
            loose.is_some_and(|loose| crate::jsvalue::truthy(&loose)) && !fast_t(jc, v)?
        }
    };
    Some(match (missing, positional.first()) {
        (false, _) => v.clone(),
        (true, Some(d)) => d.clone(),
        (true, None) => Value::str(""),
    })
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
        "tojson" => fast_tojson(jc, v, &args[2..]),
        "trim" if args.len() <= 3 => {
            let Value::Str(s) = fast_str(jc, v)? else { return None };
            let rest = match args.get(2) {
                None | Some(Value::Undef | Value::None) => s.trim_matches(is_py_space),
                // (Any other character may be two code units, which the general form takes singly.)
                Some(Value::Str(set)) if set.is_ascii() => s.trim_matches(|c| set.contains(c)),
                _ => return None,
            };
            Some(if rest.len() == s.len() {
                Value::Str(s.clone())
            } else {
                Value::str(rest)
            })
        }
        "upper" | "lower" if args.len() == 2 => {
            let Value::Str(s) = fast_str(jc, v)? else { return None };
            Some(Value::string(if &**name == "upper" {
                s.to_uppercase()
            } else {
                s.to_lowercase()
            }))
        }
        "default" | "d" => fast_default(jc, v, &args[2..]),
        "items" if args.len() == 2 => match v {
            Value::Undef => Some(Value::list(vec![])),
            Value::Map(m) if !is_data(jc, m) => Some(fast_dict_items(jc, m)),
            _ => None,
        },
        "list" if args.len() == 2 => match (v, fast_iter(jc, v)?) {
            (Value::List(l), _) => Some(Value::list(l.read().clone())),
            (_, items) => Some(items),
        },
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
            let mut map = map_with_room(r.len());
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

/// Run a native Jinja helper on its arguments, or `None` for the cases left to `jinja_builtin`.
#[inline(always)]
pub(crate) fn fast_native(jc: &JinjaClasses, native: FastNative, args: &[Value]) -> Option<Value> {
    // An argument that was not passed is `undefined`.
    let first = args.first().unwrap_or(&Value::Undef);
    match (native, args) {
        (FastNative::JinjaT, _) => fast_t(jc, first).map(Value::Bool),
        (FastNative::JinjaEq, _) => fast_eq(jc, first, args.get(1).unwrap_or(&Value::Undef), 0).map(Value::Bool),
        (FastNative::JinjaAttr, [o, name, ..]) => fast_attr(jc, o, name),
        (FastNative::JinjaItem, [o, key, ..]) => fast_item(jc, o, key),
        (FastNative::JinjaHas, [a, b, ..]) => fast_has(jc, a, b).map(Value::Bool),
        (FastNative::JinjaAdd, [a, b, ..]) => fast_add(jc, a, b),
        (FastNative::JinjaSub, [a, b, ..]) => fast_sub(a, b),
        (FastNative::JinjaLt, [a, b, ..]) => fast_order(jc, a, b).map(|c| Value::Bool(c < 0)),
        (FastNative::JinjaLe, [a, b, ..]) => fast_order(jc, a, b).map(|c| Value::Bool(c <= 0)),
        (FastNative::JinjaGt, [a, b, ..]) => fast_order(jc, a, b).map(|c| Value::Bool(c > 0)),
        (FastNative::JinjaGe, [a, b, ..]) => fast_order(jc, a, b).map(|c| Value::Bool(c >= 0)),
        (FastNative::JinjaTest, _) => fast_test(jc, args).map(Value::Bool),
        (FastNative::JinjaSetAttr, [Value::Map(m), Value::Str(k), v, ..]) if has_brand(m, jc.namespace_brand) => {
            m.write().ok()?.insert(k.to_rc(), v.clone());
            Some(Value::Undef)
        }
        (FastNative::JinjaIter, _) => fast_iter(jc, first),
        (FastNative::JinjaStr, _) => fast_str(jc, first),
        (FastNative::JinjaConcat, _) => fast_concat(jc, args),
        (FastNative::JinjaJoin, [out, ..]) => fast_join(jc, out),
        (FastNative::JinjaCall, [Value::Bound(b), rest @ ..]) => {
            let (Value::Native(n), [Value::Map(m)]) = (&b.0, b.2.as_slice()) else {
                return None;
            };
            match &**n {
                "\0jinja_dict_get" => fast_dict_get(jc, m, rest.first().unwrap_or(&Value::Undef), rest.get(1)),
                "\0jinja_dict_items" => Some(fast_dict_items(jc, m)),
                "\0jinja_dict_keys" => Some(fast_dict_keys(jc, m)),
                "\0jinja_dict_values" => Some(fast_dict_values(m)),
                _ => None,
            }
        }
        (FastNative::JinjaLen, _) => fast_len(jc, first).map(Value::Int),
        (FastNative::JinjaKw, _) => fast_kw(jc, args),
        (FastNative::JinjaNamespace, _) => fast_namespace(jc, args),
        (FastNative::JinjaLoop, _) => fast_loop(jc, args),
        (FastNative::JinjaDict, _) => fast_dict(jc, args),
        (FastNative::JinjaSlice, _) => fast_slice(args),
        (FastNative::JinjaNeg, [v, ..]) => fast_neg(v),
        (FastNative::JinjaFilter, _) => fast_filter(jc, args),
        (FastNative::JinjaUnpack, _) => fast_unpack(jc, args),
        (FastNative::JinjaArgs, _) => fast_args(jc, args),
        (FastNative::JinjaDeepSort, _) => fast_deep_sort(jc, first, 64),
        (FastNative::JinjaData, _) => fast_data(jc, first, matches!(args.get(1), Some(Value::Bool(true))), 0),
        _ => None,
    }
}

/// `J.call(J.attr(obj, "get"), key, def)` on a dict, or `None` when `obj` is not one.
pub(crate) fn fast_get(jc: &JinjaClasses, obj: &Value, key: &Value, def: Option<&Value>) -> Option<Value> {
    let Value::Map(m) = obj else { return None };
    if let Some(class) = m.class()
        && [
            jc.data_brand,
            jc.namespace_brand,
            jc.loop_brand,
            jc.cycler_brand,
            jc.joiner_brand,
        ]
        .contains(&class.brand())
    {
        return None;
    }
    fast_dict_get(jc, m, key, def)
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
            args_slow: fn_at(20)?,
            deep_sort_slow: fn_at(21)?,
            names: Names::new(),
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
            ("args", "\0jinja_args"),
            ("deep_sort", "\0jinja_deep_sort"),
            ("data", "\0jinja_data"),
        ] {
            out.insert(Rc::from(prop), Value::Native(native.into()));
        }
        Ok(Value::map(out))
    }

    /// Fallback dispatch when a `"\0jinja.*"` native is called outside `fast_native` or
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
            "\0jinja_args" => match fast_args(&jc, &args) {
                Some(v) => Ok(v),
                None => self.call_value(&jc.args_slow, args),
            },
            "\0jinja_deep_sort" => match fast_deep_sort(&jc, args.first().unwrap_or(&Value::Undef), 64) {
                Some(v) => Ok(v),
                None => self.call_value(&jc.deep_sort_slow, args),
            },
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

/// The helpers that have a native form do in it what they do in TSX. `jinja_helpers.tsx` calls each both
/// ways on many arguments, and renders the calls whose results or errors differ.
#[cfg(test)]
mod tests {
    use crate::{View, emit::Encoder, emit::RunCache};
    use serde_json::json;

    /// Call the helpers of `kind` both ways (for `filter`, the filter `name`).
    fn assert_same(kind: &str, name: &str) {
        let enc = Encoder::from_file(affordance_test_support::tokenizer().to_str().unwrap()).unwrap();
        let app = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/jinja_helpers.tsx");
        let view = View::load(&app, "Main", &enc).unwrap();
        let state = crate::value::state(&json!({"kind": kind, "name": name}));
        let now = chrono::NaiveDateTime::default();
        let page = view.render(&enc, state, &mut RunCache::new(false), now).unwrap();
        let differ = enc.decode(&page.ids).unwrap();
        let shown: String = differ.chars().take(4000).collect();
        assert!(differ.is_empty(), "{kind} {name}: these calls differ:\n{shown}");
    }

    #[test]
    fn a_native_filter_gives_what_its_tsx_form_gives() {
        for name in [
            "tojson", "trim", "upper", "lower", "default", "d", "items", "list", "string", "length", "safe",
        ] {
            assert_same("filter", name);
        }
    }

    #[test]
    fn native_arguments_namespaces_loops_and_sorted_dicts_are_what_the_tsx_forms_make() {
        assert_same("one", "");
        assert_same("two", "");
    }

    #[test]
    fn a_native_helper_leaves_an_object_the_program_goes_on_using_as_it_was() {
        assert_same("kept", "");
    }
}
