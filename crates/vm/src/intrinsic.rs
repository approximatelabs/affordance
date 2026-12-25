//! Built-in functions and methods as values, and the prototypes that define the methods.
use crate::{ast::Sym, value::Value};
use std::{fmt, ops::Deref, rc::Rc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Prototype {
    Object,
    Array,
    Map,
    Set,
    Error,
    String,
    Number,
    Boolean,
    RegExp,
    Function,
    Fragment,
    Promise,
}

/// A built-in function. A method keeps the prototype that defines it, whatever it is called on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Native {
    pub owner: Option<Prototype>,
    pub name: Sym,
}
impl From<Sym> for Native {
    fn from(name: Sym) -> Self {
        Self { owner: None, name }
    }
}
impl From<&str> for Native {
    fn from(name: &str) -> Self {
        Sym::from(name).into()
    }
}
impl Deref for Native {
    type Target = str;
    fn deref(&self) -> &str {
        &self.name
    }
}
impl fmt::Display for Native {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.name.fmt(f)
    }
}
impl Native {
    pub fn is_namespace(&self) -> bool {
        self.owner.is_none() && matches!(&**self, "Math" | "JSON")
    }
}

/// A built-in method that is about to be called. Only one that a program holds has to be a `Native`.
#[derive(Clone, Copy)]
pub(crate) struct Method {
    pub owner: Prototype,
    pub name: &'static str,
}
impl From<Method> for Value {
    fn from(method: Method) -> Self {
        Value::Native(Native {
            owner: Some(method.owner),
            name: method.name.into(),
        })
    }
}

/// The methods of each built-in prototype.
const PROTOTYPES: &[(Prototype, &[&str])] = &[
    (
        Prototype::Object,
        &[
            "hasOwnProperty",
            "toString",
            "valueOf",
            "isPrototypeOf",
            "propertyIsEnumerable",
            "toLocaleString",
        ],
    ),
    (
        Prototype::Array,
        &[
            "at",
            "concat",
            "entries",
            "every",
            "fill",
            "filter",
            "find",
            "findIndex",
            "findLast",
            "findLastIndex",
            "flat",
            "flatMap",
            "forEach",
            "includes",
            "indexOf",
            "join",
            "keys",
            "lastIndexOf",
            "map",
            "pop",
            "push",
            "reduce",
            "reduceRight",
            "reverse",
            "shift",
            "slice",
            "some",
            "sort",
            "splice",
            "toReversed",
            "toSorted",
            "toSpliced",
            "toString",
            "unshift",
            "values",
            "with",
        ],
    ),
    (
        Prototype::Map,
        &[
            "get", "set", "has", "delete", "clear", "forEach", "keys", "values", "entries",
        ],
    ),
    (
        Prototype::Set,
        &["add", "has", "delete", "clear", "forEach", "keys", "values", "entries"],
    ),
    (Prototype::Error, &["toString"]),
    (
        Prototype::String,
        &[
            "trim",
            "trimStart",
            "trimEnd",
            "trimLeft",
            "trimRight",
            "toLowerCase",
            "toLocaleLowerCase",
            "toUpperCase",
            "toLocaleUpperCase",
            "toString",
            "valueOf",
            "startsWith",
            "endsWith",
            "includes",
            "indexOf",
            "lastIndexOf",
            "charAt",
            "charCodeAt",
            "codePointAt",
            "at",
            "substring",
            "substr",
            "slice",
            "padStart",
            "padEnd",
            "repeat",
            "concat",
            "split",
            "replace",
            "replaceAll",
            "match",
            "matchAll",
            "search",
            "localeCompare",
        ],
    ),
    (Prototype::Number, &["toString", "toFixed", "valueOf"]),
    (Prototype::Boolean, &["toString", "valueOf"]),
    (Prototype::RegExp, &["toString", "exec", "test"]),
    (Prototype::Function, &["call", "apply", "bind", "toString"]),
    (
        Prototype::Fragment,
        &[
            "slice",
            "at",
            "includes",
            "trim",
            "trimStart",
            "trimEnd",
            "startsWith",
            "endsWith",
            "indexOf",
            "lastIndexOf",
        ],
    ),
    (Prototype::Promise, &["then", "catch", "finally"]),
];

/// The name of a built-in method, and which prototypes have one of that name.
#[derive(Debug, Clone, Copy)]
pub struct MethodName {
    name: &'static str,
    /// A bit for each `Prototype`.
    owners: u16,
}

impl MethodName {
    #[inline]
    fn is_of(&self, owner: Prototype) -> bool {
        self.owners & 1 << owner as u16 != 0
    }

    /// The method `value` has under this name: its own prototype's, or else `Object`'s.
    pub(crate) fn of(&self, value: &Value) -> Option<Method> {
        use Prototype::*;
        let own = match value {
            Value::Undef | Value::None => return None,
            Value::Promise(_) => Promise,
            Value::Map(m) if self.is_of(Error) && m.class().is_some_and(|c| c.error_kind().is_some()) => Error,
            Value::List(_) => Array,
            Value::Coll(c) if c.read().set => Set,
            Value::Coll(_) => Map,
            Value::Str(_) => String,
            Value::Int(_) | Value::Float(_) | Value::BigInt(_) => Number,
            Value::Bool(_) => Boolean,
            Value::Regex(_) => RegExp,
            Value::Frag(_) => Fragment,
            v if self.is_of(Function) && v.is_callable() => Function,
            _ => Object,
        };
        let owner = if self.is_of(own) {
            own
        } else if self.is_of(Object) {
            Object
        } else {
            return None;
        };
        Some(Method {
            owner,
            name: match (owner, self.name) {
                (String, "trimLeft") => "trimStart",
                (String, "trimRight") => "trimEnd",
                (Set, "keys") => "values",
                (_, name) => name,
            },
        })
    }
}

/// Every method name once, in the first free place from the one its spelling gives.
static METHOD_NAMES: [MethodName; PLACES] = method_names();
const PLACES: usize = 256;

const fn place(name: &[u8]) -> usize {
    let n = name.len();
    if n == 0 {
        return 0;
    }
    (n + 7 * name[0] as usize + 29 * name[n / 2] as usize + 3 * name[n - 1] as usize) % PLACES
}

const fn method_names() -> [MethodName; PLACES] {
    const fn equal(a: &[u8], b: &[u8]) -> bool {
        let mut i = 0;
        while i < a.len() && i < b.len() && a[i] == b[i] {
            i += 1;
        }
        i == a.len() && i == b.len()
    }
    let mut names = [MethodName { name: "", owners: 0 }; PLACES];
    let mut p = 0;
    while p < PROTOTYPES.len() {
        let (owner, methods) = PROTOTYPES[p];
        let mut m = 0;
        while m < methods.len() {
            let mut at = place(methods[m].as_bytes());
            while names[at].owners != 0 && !equal(names[at].name.as_bytes(), methods[m].as_bytes()) {
                at = (at + 1) % PLACES;
            }
            names[at].name = methods[m];
            names[at].owners |= 1 << owner as u16;
            m += 1;
        }
        p += 1;
    }
    names
}

/// `name` as the name of a built-in method, or `None` when no prototype has it.
pub fn method_name(name: &str) -> Option<&'static MethodName> {
    let mut at = place(name.as_bytes());
    loop {
        let known = &METHOD_NAMES[at];
        if known.owners == 0 {
            return None;
        }
        if known.name == name {
            return Some(known);
        }
        at = (at + 1) % PLACES;
    }
}

/// The built-in method `name` of `value`.
pub fn member(value: &Value, name: &str) -> Option<Value> {
    method_name(name)?.of(value).map(Value::from)
}

/// Whether every object has a built-in method `name`.
pub fn is_object_method(name: &str) -> bool {
    method_name(name).is_some_and(|known| known.is_of(Prototype::Object))
}

impl crate::interp::Interp<'_> {
    pub(crate) fn object_method(
        &mut self,
        receiver: &Value,
        name: &str,
        args: &[Value],
    ) -> crate::interp::RResult<Value> {
        if name == "toString" {
            let tag = match receiver {
                Value::Undef => "Undefined",
                Value::None => "Null",
                Value::List(_) => "Array",
                Value::Coll(c) => {
                    if c.read().set {
                        "Set"
                    } else {
                        "Map"
                    }
                }
                Value::Map(m) if m.class().is_some_and(|c| c.error_kind().is_some()) => "Error",
                Value::Str(_) => "String",
                Value::Bool(_) => "Boolean",
                Value::Int(_) | Value::Float(_) | Value::BigInt(_) => "Number",
                Value::Regex(_) => "RegExp",
                Value::Promise(_) => "Promise",
                Value::Native(n) if n.is_namespace() => &**n,
                v if v.is_callable() => "Function",
                _ => "Object",
            };
            return Ok(Value::string(format!("[object {tag}]")));
        }
        if matches!(receiver, Value::None | Value::Undef) {
            return Err("TypeError: Cannot convert undefined or null to object".into());
        }
        if name == "valueOf" {
            return if !receiver.is_object() {
                Err("primitive wrapper objects are not supported".into())
            } else {
                Ok(receiver.clone())
            };
        }
        if name == "toLocaleString" {
            let function = self.get_prop(receiver, "toString")?;
            return self.call_with_receiver(&function, receiver.clone(), vec![]);
        }
        if name == "isPrototypeOf" {
            let mut at = match args.first() {
                Some(Value::Class(c)) => c.parent.clone(),
                _ => None,
            };
            while let Some(c) = at {
                if matches!(receiver,Value::Class(owner) if Rc::ptr_eq(owner,&c)) {
                    return Ok(Value::Bool(true));
                }
                at = c.parent.clone();
            }
            return Ok(Value::Bool(false));
        }
        let key = crate::jsvalue::try_to_string(args.first().unwrap_or(&Value::Undef))?;
        let enumerable = name == "propertyIsEnumerable";
        let own = match receiver {
            Value::Map(m) => {
                m.read().contains_key(key.as_str())
                    || !enumerable && m.ext().is_some_and(|e| e.hidden.borrow().contains_key(key.as_str()))
            }
            Value::List(l) => {
                key == "length" && !enumerable
                    || crate::jsvalue::array_index_of(&Value::str(&key)).is_some_and(|i| i < l.read().len())
            }
            Value::Str(s) => {
                key == "length" && !enumerable
                    || crate::jsvalue::array_index_of(&Value::str(&key)).is_some_and(|i| i < s.char_count())
            }
            Value::Class(c) => {
                c.statics.read().contains_key(key.as_str())
                    && (!enumerable || !c.static_methods.contains_key(key.as_str()))
            }
            Value::Regex(_) => key == "lastIndex" && !enumerable,
            Value::Native(n) if n.owner.is_none() => {
                crate::jsbuiltins::global_function(n, &key).is_some()
                    || crate::jsbuiltins::global_constant(n, &key).is_some()
            }
            _ => false,
        };
        Ok(Value::Bool(own))
    }
}
