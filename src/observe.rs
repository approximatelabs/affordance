//! Dependencies of a prepared document on its immutable render context.
use crate::value::Value;
use serde_json::Value as J;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
};

#[derive(Clone, Default)]
pub(crate) struct Reads {
    all: bool,
    fields: BTreeSet<String>,
    /// The clock as text (`formatNow(format)`): what the render printed, so a page that prints
    /// the date is the same page until the date changes, not every millisecond.
    formats: BTreeSet<String>,
}
impl Reads {
    pub(crate) fn unchanged(&self, before: &J, after: &J) -> bool {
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
    static IS_ACTIVE: Cell<bool> = const { Cell::new(false) };
}

#[inline]
pub(crate) fn active() -> bool {
    IS_ACTIVE.with(Cell::get)
}

pub(crate) fn capture<T>(root: &Value, run: impl FnOnce() -> Result<T, String>) -> Result<(T, Reads), String> {
    let root = match root {
        Value::Map(m) => Rc::as_ptr(m) as usize,
        _ => 0,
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
    IS_ACTIVE.with(|b| b.set(true));
    struct Reset(Option<Active>);
    impl Drop for Reset {
        fn drop(&mut self) {
            let prev = self.0.take();
            let was_active = prev.is_some();
            ACTIVE.with(|slot| *slot.borrow_mut() = prev);
            IS_ACTIVE.with(|b| b.set(was_active));
        }
    }
    let reset = Reset(previous);
    let result = run();
    let reads = ACTIVE.with(|slot| slot.borrow_mut().take().unwrap().reads);
    drop(reset);
    result.map(|value| (value, reads))
}
pub(crate) fn field(value: &Value, key: &str) {
    if !IS_ACTIVE.with(Cell::get) {
        return;
    }
    let Value::Map(map) = value else { return };
    ACTIVE.with(|slot| {
        if let Some(active) = slot.borrow_mut().as_mut()
            && active.root == Rc::as_ptr(map) as usize
            && !active.reads.all
        {
            active.reads.fields.insert(key.into());
        }
    });
}
pub(crate) fn escape(value: &Value) {
    if !IS_ACTIVE.with(Cell::get) {
        return;
    }
    let Value::Map(map) = value else { return };
    ACTIVE.with(|slot| {
        if let Some(active) = slot.borrow_mut().as_mut()
            && active.root == Rc::as_ptr(map) as usize
        {
            active.reads.all = true;
        }
    });
}
pub(crate) fn clock() {
    ACTIVE.with(|slot| {
        if let Some(active) = slot.borrow_mut().as_mut() {
            active.reads.fields.insert("clock_ms".into());
        }
    });
}
/// The render printed the clock in `format` (a valid strftime format): it depends on that text.
pub(crate) fn clock_format(format: &str) {
    ACTIVE.with(|slot| {
        if let Some(active) = slot.borrow_mut().as_mut() {
            active.reads.formats.insert(format.into());
        }
    });
}
