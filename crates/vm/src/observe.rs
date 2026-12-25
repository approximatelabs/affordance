//! Dependencies of a prepared document on its immutable render context.
use crate::value::Value;
use serde_json::Value as J;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
};

#[derive(Clone, Default)]
pub struct Reads {
    all: bool,
    fields: BTreeSet<String>,
    /// The clock as text (`formatNow(format)`): what the render printed, so a page that prints
    /// the date is the same page until the date changes, not every millisecond.
    formats: BTreeSet<String>,
}
impl Reads {
    pub fn unchanged(&self, before: &J, after: &J) -> bool {
        if self.all {
            return before == after;
        }
        self.fields.iter().all(|key| before.get(key) == after.get(key))
            && (self.formats.is_empty() || self.fields.contains("clock_ms") || {
                let at = |context: &J| {
                    context["clock_ms"]
                        .as_i64()
                        .and_then(chrono::DateTime::from_timestamp_millis)
                        .map(|d| d.naive_utc())
                };
                match (at(before), at(after)) {
                    (Some(a), Some(b)) => self
                        .formats
                        .iter()
                        .all(|f| a.format(f).to_string() == b.format(f).to_string()),
                    _ => false,
                }
            })
    }
}
struct Active {
    root: usize,
    reads: Reads,
}
thread_local! {
    static ACTIVE: RefCell<Option<Active>> = const { RefCell::new(None) };
    static ROOT: Cell<usize> = const { Cell::new(0) };
}

/// The address of the object whose reads are recorded, 0 when none are. A run of the instruction
/// loop asks once and compares each object it reads from ([`is_root`]).
#[inline]
pub(crate) fn root() -> usize {
    ROOT.with(Cell::get)
}

#[inline]
pub(crate) fn active() -> bool {
    root() != 0
}

/// Whether `value` is the object at the address `root`.
#[inline(always)]
pub(crate) fn is_root(value: &Value, root: usize) -> bool {
    matches!(value, Value::Map(m) if Rc::as_ptr(m) as usize == root)
}

pub fn capture<T>(root: &Value, run: impl FnOnce() -> Result<T, String>) -> Result<(T, Reads), String> {
    let root = match root {
        Value::Map(m) => Rc::as_ptr(m) as usize,
        // (No object is at this address.)
        _ => 1,
    };
    let previous = ACTIVE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(active) = slot.as_mut() {
            active.reads.all = true;
        }
        slot.replace(Active {
            root,
            reads: Reads::default(),
        })
    });
    ROOT.with(|at| at.set(root));
    struct Reset(Option<Active>);
    impl Drop for Reset {
        fn drop(&mut self) {
            let before = self.0.take();
            ROOT.with(|at| at.set(before.as_ref().map_or(0, |active| active.root)));
            ACTIVE.with(|slot| *slot.borrow_mut() = before);
        }
    }
    let reset = Reset(previous);
    let result = run();
    let reads = ACTIVE.with(|slot| slot.borrow_mut().take().unwrap().reads);
    drop(reset);
    result.map(|value| (value, reads))
}
fn record(add: impl FnOnce(&mut Reads)) {
    ACTIVE.with(|slot| {
        if let Some(active) = slot.borrow_mut().as_mut() {
            add(&mut active.reads);
        }
    });
}
/// `value[key]` was read.
pub(crate) fn field(value: &Value, key: &str) {
    if is_root(value, root()) {
        record(|reads| {
            if !reads.all {
                reads.fields.insert(key.into());
            }
        });
    }
}
/// `value` went where its reads are not seen.
pub(crate) fn escape(value: &Value) {
    if is_root(value, root()) {
        record(|reads| reads.all = true);
    }
}
pub(crate) fn clock() {
    record(|reads| {
        reads.fields.insert("clock_ms".into());
    });
}
/// The render printed the clock in `format` (a valid strftime format): it depends on that text.
pub(crate) fn clock_format(format: &str) {
    record(|reads| {
        reads.formats.insert(format.into());
    });
}
