//! Document construction: element identity, computed styles, actions and lifecycle declarations.
//! Produces the shared structured token stream; `emit::Live` owns measurement and viewport layout.
use super::*;

/// The children an element has so far, which give the next one its place among them. Each edit is
/// reversible while the child it was for is being constructed. A failed subtree cannot reserve a
/// sibling key or shift its fallback's position.
#[derive(Clone, Default)]
pub(super) struct Siblings {
    /// How many there are of each name. (A program names few elements, so these are scanned.)
    names: Vec<(Sym, usize)>,
    /// The keys they have given.
    keys: Option<Box<crate::hash::HashSet<Sym>>>,
    edits: Vec<SiblingEdit>,
}
#[derive(Clone)]
enum SiblingEdit {
    /// One more child of the name at this place in `names`.
    Named(usize),
    Keyed(Sym),
}
impl Siblings {
    /// How many children of this name came before the one that is starting.
    fn next(&mut self, name: &Sym) -> usize {
        let known = self.names.iter().position(|(n, _)| Rc::ptr_eq(n, name) || n == name);
        let at = known.unwrap_or_else(|| {
            self.names.push((name.clone(), 0));
            self.names.len() - 1
        });
        self.edits.push(SiblingEdit::Named(at));
        let count = &mut self.names[at].1;
        *count += 1;
        *count - 1
    }
    /// Give the child that is starting its key. False when a sibling has it.
    fn give(&mut self, key: &str) -> bool {
        let key = Sym::from(key);
        let free = self.keys.get_or_insert_default().insert(key.clone());
        if free {
            self.edits.push(SiblingEdit::Keyed(key));
        }
        free
    }
    fn rollback(&mut self, to: usize) {
        while self.edits.len() > to {
            match self.edits.pop() {
                Some(SiblingEdit::Named(at)) => self.names[at].1 -= 1,
                Some(SiblingEdit::Keyed(key)) => {
                    self.keys.as_mut().expect("it holds the key").remove(&key);
                }
                None => return,
            }
        }
    }
    fn clear(&mut self) {
        self.names.clear();
        self.keys = None;
        self.edits.clear();
    }
}

/// Where a render is in the tree of elements: each one's name, with its place among its siblings
/// of that name or its key, outermost first.
#[derive(Clone, Default)]
pub(super) struct Path {
    /// The text of each step, after a slash.
    steps: String,
}
impl Path {
    pub(super) fn push(&mut self, step: std::fmt::Arguments) {
        use std::fmt::Write;
        self.steps.push('/');
        self.steps.write_fmt(step).expect("a string takes any text");
    }
    /// Go into a child known by how many of its name came before it.
    fn push_place(&mut self, name: &str, place: usize) {
        self.steps.push('/');
        self.steps.push_str(name);
        self.steps.push(':');
        match u8::try_from(place) {
            Ok(digit @ 0..=9) => self.steps.push((b'0' + digit) as char),
            _ => self.steps.push_str(&place.to_string()),
        }
    }
    /// The steps, a slash between each two.
    pub(super) fn text(&self) -> &str {
        self.steps.get(1..).unwrap_or_default()
    }
    fn len(&self) -> usize {
        self.steps.len()
    }
}

struct ComponentCall {
    function: Value,
    props: Vec<(Sym, Value)>,
}
#[derive(Clone, Copy)]
pub(crate) struct DocumentMark {
    /// The length of the path (`Path::len`): longer inside an element than outside it.
    pub(crate) path: usize,
    ancestry: usize,
    siblings: usize,
    pub(crate) identity_edits: usize,
    hooks: usize,
    handlers: usize,
    effects: usize,
    events: usize,
    callbacks: usize,
    mounts: usize,
    seen: usize,
}
pub(crate) struct Element {
    closes: usize,
    component: Option<ComponentCall>,
    pub(crate) mark: DocumentMark,
}

/// Detached document-stack slice belonging to a suspended async activation with open JSX elements.
pub(crate) struct SuspendedDoc {
    base_path: usize,
    base_ancestry: usize,
    base_siblings: usize,
    base_hooks: usize,
    path: String,
    ancestry: Vec<(Sym, Rc<Vec<(Sym, Value)>>)>,
    siblings: Vec<Siblings>,
    hooks: Vec<usize>,
}

pub(crate) struct Ui {
    path: Path,
    siblings: Vec<Siblings>,
    hooks: Vec<usize>,
    seen: Map,
    memo: crate::hash::HashMap<(usize, String), usize>,
    updates: Map,
}

pub(crate) struct MountPending {
    key: String,
    child_name: Sym,
    app: Sym,
    entry: Sym,
    model: Option<serde_json::Value>,
    machines: Vec<serde_json::Value>,
    persistence: Option<String>,
    hidden: usize,
    pub(crate) mark: DocumentMark,
}

/// What an action's metadata says: `json` writes it, and `is` compares it with what was written.
struct ActionMeta<'a> {
    name: &'a str,
    /// Its element's label.
    target: &'a str,
    handler: &'a Value,
    /// The handler's place among this render's.
    index: usize,
    attrs: &'a [(Sym, Value)],
    args_schema: Option<&'a Value>,
}

impl<'a> ActionMeta<'a> {
    /// An arrow's or a declared function's parameters name the arguments (`onRun={lookup}`): the
    /// fields its one parameter takes apart, if it does, or else the parameters themselves.
    fn parameters(&self) -> (Option<&'a [crate::ast::Param]>, &'a [crate::ast::Param]) {
        match self.handler {
            Value::Lambda(l, _) => (l.props.as_deref(), &l.params),
            Value::Func(f) => (f.props.as_deref(), &f.params),
            _ => (None, &[]),
        }
    }

    fn params(&self) -> impl Iterator<Item = &'a str> {
        let (fields, params) = self.parameters();
        fields.unwrap_or(params).iter().map(|p| &*p.name)
    }

    fn required(&self) -> impl Iterator<Item = &'a str> {
        let fields = self.parameters().0.unwrap_or_default().iter();
        fields.filter(|p| p.default.is_none()).map(|p| &*p.name)
    }

    fn object_param(&self) -> bool {
        let (fields, params) = self.parameters();
        fields.is_none() && !params.is_empty()
    }

    /// Scalar props travel with the action (harness callbacks read after=, every=, event=).
    fn props(&self) -> impl Iterator<Item = &'a (Sym, Value)> {
        self.attrs.iter().filter(|(name, v)| {
            matches!(v, Value::Int(_) | Value::Float(_) | Value::Str(_) | Value::Bool(_))
                || (&**name == "default" && matches!(v, Value::Map(_)))
        })
    }

    fn json(&self) -> serde_json::Value {
        let mut meta = serde_json::json!({
            "name": self.name,
            "target": self.target,
            "params": self.params().collect::<Vec<_>>(),
            "required_params": self.required().collect::<Vec<_>>(),
            "object_param": self.object_param(),
            "handler": self.index,
            "props": attrs_json(self.props()),
        });
        if let Some(schema) = self.args_schema {
            meta["args_schema"] = schema.to_json();
        }
        meta
    }

    /// Whether `meta` is what `json` writes, field by field in its order.
    fn is(&self, meta: &serde_json::Value) -> bool {
        let Some(meta) = meta
            .as_object()
            .filter(|m| m.len() == 7 + usize::from(self.args_schema.is_some()))
        else {
            return false;
        };
        let mut fields = meta.iter();
        let mut next = |name: &str, is: &dyn Fn(&serde_json::Value) -> bool| {
            fields.next().is_some_and(|(written, v)| written == name && is(v))
        };
        next("name", &|v| v == self.name)
            && next("target", &|v| v == self.target)
            && next("params", &|v| names_are_json(self.params(), v))
            && next("required_params", &|v| names_are_json(self.required(), v))
            && next("object_param", &|v| *v == self.object_param())
            && next("handler", &|v| v.as_u64() == Some(self.index as u64))
            && next("props", &|v| attrs_are_json(self.props(), v))
            && self
                .args_schema
                .is_none_or(|schema| next("args_schema", &|v| schema.is_json(v)))
    }
}

/// Whether `json` is the list of `names`.
fn names_are_json<'a>(mut names: impl Iterator<Item = &'a str>, json: &serde_json::Value) -> bool {
    let Some(json) = json.as_array() else {
        return false;
    };
    json.iter()
        .all(|written| names.next().is_some_and(|name| written == name))
        && names.next().is_none()
}

/// Whether an attribute that holds this value is part of a span's metadata.
fn travels(v: &Value) -> bool {
    !v.is_callable() && !matches!(v, Value::Frag(_) | Value::Promise(_))
}

/// The object that `attrs` make as JSON.
fn attrs_json<'a>(attrs: impl Iterator<Item = &'a (Sym, Value)>) -> serde_json::Map<String, serde_json::Value> {
    attrs.map(|(name, v)| (name.to_string(), v.to_json())).collect()
}

/// Whether `json` is `attrs_json` of `attrs`.
fn attrs_are_json<'a>(mut attrs: impl Iterator<Item = &'a (Sym, Value)>, json: &serde_json::Value) -> bool {
    let Some(json) = json.as_object() else {
        return false;
    };
    json.iter()
        .all(|(name, written)| attrs.next().is_some_and(|(k, v)| **k == **name && v.is_json(written)))
        && attrs.next().is_none()
}

/// The token box a computed style makes (its cap, overflow, marker; `pad` and `scroll` resolved
/// by the caller).
pub(crate) fn box_kind(
    style: &crate::style::Computed,
    pad: Option<u32>,
    scroll: Option<crate::emit::Scroll>,
) -> SpanKind {
    box_kind_graded(style, pad, scroll, None)
}

/// `box_kind`, with a positional alternative (a result under `result:nth-last`).
pub(crate) fn box_kind_graded(
    style: &crate::style::Computed,
    pad: Option<u32>,
    scroll: Option<crate::emit::Scroll>,
    graded: Option<Rc<crate::emit::Graded>>,
) -> SpanKind {
    use crate::{emit::Drop, style::Overflow};
    SpanKind::Box {
        max_tokens: style.max_tokens,
        tok_size: style.tok_size,
        clip: match style.overflow {
            Overflow::ClipStart => crate::emit::Clip::Start,
            Overflow::ClipMiddle => crate::emit::Clip::Middle,
            Overflow::Elide => crate::emit::Clip::Elide,
            _ => crate::emit::Clip::End,
        },
        drop_step: style.drop_step,
        graded,
        pad,
        more: style.more.clone(),
        drop: match style.overflow {
            Overflow::DropStart => Drop::Start,
            Overflow::DropEnd => Drop::End,
            Overflow::DropChildren => Drop::Children,
            _ => Drop::None,
        },
        scroll,
    }
}

impl<'p> Interp<'p> {
    fn enter_element(&mut self, name: &Sym, props: &[(Sym, Value)]) -> RResult<()> {
        let siblings = self.sibling_counts.last_mut().unwrap();
        let place = siblings.next(name);
        if let Some((_, value)) = props.iter().find(|(n, _)| &**n == "key") {
            if !matches!(value, Value::Str(_) | Value::Int(_) | Value::Float(_)) {
                return err("element key must be a string or number");
            }
            let key = crate::jsvalue::to_string(value);
            if !siblings.give(&key) {
                return err(format!("duplicate sibling key `{key}`"));
            }
            self.path.push(format_args!("{name}#{}:{key}", key.len()));
        } else {
            self.path.push_place(name, place);
        }
        if self.descendants {
            self.ancestry.push((name.clone(), Rc::new(props.to_vec())));
        }
        let siblings = self.spare_siblings.pop().unwrap_or_default();
        self.sibling_counts.push(siblings);
        self.hook_counts.push(0);
        Ok(())
    }

    // ---------------- markup ----------------

    pub(crate) fn document_mark(&self) -> DocumentMark {
        DocumentMark {
            path: self.path.len(),
            ancestry: self.ancestry.len(),
            siblings: self.sibling_counts.len(),
            identity_edits: self.sibling_counts.last().unwrap().edits.len(),
            hooks: self.hook_counts.len(),
            handlers: self.handlers.len(),
            effects: self.effect_decls.len(),
            events: self.event_decls.len(),
            callbacks: self.callback_decls.len(),
            mounts: self.mount_decls.len(),
            seen: self.ui_seen.len(),
        }
    }
    fn leave_document(&mut self, mark: DocumentMark) {
        self.path.steps.truncate(mark.path);
        self.ancestry.truncate(mark.ancestry);
        while self.sibling_counts.len() > mark.siblings
            && let Some(mut siblings) = self.sibling_counts.pop()
        {
            siblings.clear();
            self.spare_siblings.push(siblings);
        }
        self.hook_counts.truncate(mark.hooks);
    }
    pub(crate) fn abort_document(&mut self, mark: DocumentMark) {
        self.leave_document(mark);
        self.sibling_counts.last_mut().unwrap().rollback(mark.identity_edits);
        self.handlers.truncate(mark.handlers);
        self.effect_decls.truncate(mark.effects);
        self.event_decls.truncate(mark.events);
        self.callback_decls.truncate(mark.callbacks);
        self.mount_decls.truncate(mark.mounts);
        self.ui_seen.truncate(mark.seen);
    }
    pub(crate) fn abort_elements(&mut self, mut marks: Vec<DocumentMark>) {
        marks.sort_by_key(|mark| std::cmp::Reverse((mark.path, mark.identity_edits)));
        for mark in marks {
            self.abort_document(mark);
        }
    }
    /// Detach the document-stack frames pushed since `base` when an async activation suspends
    /// inside an open JSX element, so concurrent tasks run against a clean document stack.
    pub(crate) fn suspend_document(&mut self, base: DocumentMark) -> SuspendedDoc {
        SuspendedDoc {
            base_path: base.path,
            base_ancestry: base.ancestry,
            base_siblings: base.siblings,
            base_hooks: base.hooks,
            path: self.path.steps.split_off(base.path.min(self.path.len())),
            ancestry: self.ancestry.split_off(base.ancestry.min(self.ancestry.len())),
            siblings: self
                .sibling_counts
                .split_off(base.siblings.min(self.sibling_counts.len())),
            hooks: self.hook_counts.split_off(base.hooks.min(self.hook_counts.len())),
        }
    }
    /// Re-attach a suspended activation's document-stack slice and rebase its open element marks
    /// against the current document state.
    pub(crate) fn resume_document(&mut self, doc: SuspendedDoc, marks: &mut [&mut DocumentMark]) {
        let cur = self.document_mark();
        self.path.steps.push_str(&doc.path);
        self.ancestry.extend(doc.ancestry);
        self.sibling_counts.extend(doc.siblings);
        self.hook_counts.extend(doc.hooks);
        for mark in marks {
            let rel_path = mark.path.saturating_sub(doc.base_path);
            let rel_ancestry = mark.ancestry.saturating_sub(doc.base_ancestry);
            let rel_siblings = mark.siblings.saturating_sub(doc.base_siblings);
            let rel_hooks = mark.hooks.saturating_sub(doc.base_hooks);
            if rel_siblings == 0 {
                mark.identity_edits = mark.identity_edits.min(cur.identity_edits);
            }
            mark.path = cur.path + rel_path;
            mark.ancestry = cur.ancestry + rel_ancestry;
            mark.siblings = cur.siblings + rel_siblings;
            mark.hooks = cur.hooks + rel_hooks;
            mark.handlers = cur.handlers;
            mark.effects = cur.effects;
            mark.events = cur.events;
            mark.callbacks = cur.callbacks;
            mark.mounts = cur.mounts;
            mark.seen = cur.seen;
        }
    }
    /// Shared computed-style lowering. Native boxes and component wrappers use the same box.
    fn open_style_box(
        &mut self,
        name: &str,
        props: &[(Sym, Value)],
        style: &crate::style::Computed,
        intrinsic: bool,
        out: &mut dyn Out,
    ) -> RResult<usize> {
        if self.initializing > 0 && style.scrolls() {
            return err("scroll viewports belong in component functions, not module initializers");
        }
        if !intrinsic && !style.boxed() {
            return Ok(0);
        }
        let label: Rc<str> = props
            .iter()
            .find(|(n, _)| &**n == "label")
            .or_else(|| props.iter().find(|(n, _)| &**n == "id"))
            .map(|(_, v)| Rc::from(crate::jsvalue::to_string(v)))
            .unwrap_or_else(|| Rc::from(if intrinsic { "" } else { name }));
        let scroll = if style.scrolls() {
            let key: Sym = Rc::from(format!("{}/$scroll", self.path.text()));
            let offset = self
                .ui_value(&key)
                .and_then(|v| match v {
                    Value::Int(n) => usize::try_from(n).ok(),
                    _ => None,
                })
                .unwrap_or(0);
            self.ui_seen.insert(key.clone(), Value::Int(offset as i64));
            let callback = props
                .iter()
                .find(|(n, _)| &**n == "onScroll")
                .map_or(Value::Undef, |(_, v)| v.clone());
            let handler = self.handlers.len();
            self.handlers.push(Value::Bound(Rc::new((
                Value::Native("\0scroll".into()),
                Value::Undef,
                vec![Value::Setter(key), callback],
            ))));
            let target =
                if label.is_empty() || (!intrinsic && !props.iter().any(|(n, _)| matches!(&**n, "label" | "id"))) {
                    self.path.text().to_string()
                } else {
                    label.to_string()
                };
            let action = Rc::new(SpanSpec {
                label: Rc::from("scroll"),
                kind: SpanKind::Affordance,
                meta: serde_json::json!({"name":"scroll","target":target,"params":["by"],"required_params":["by"],"object_param":false,"handler":handler,"props":{},"args_schema":{"type":"object","properties":{"by":{"type":"integer"}},"required":["by"]}}),
            });
            Some(crate::emit::Scroll { offset, action })
        } else {
            None
        };
        let pad = style.pad.as_deref().map(|s| self.special_id(s)).transpose()?;
        out.open(Rc::new(SpanSpec {
            label,
            kind: box_kind(style, pad, scroll),
            meta: if intrinsic {
                serde_json::json!({})
            } else {
                serde_json::json!({"component":name})
            },
        }));
        Ok(1)
    }

    pub(crate) fn take_ui(&mut self) -> Ui {
        Ui {
            path: std::mem::take(&mut self.path),
            siblings: std::mem::take(&mut self.sibling_counts),
            hooks: std::mem::take(&mut self.hook_counts),
            seen: std::mem::take(&mut self.ui_seen),
            memo: std::mem::take(&mut self.memo_counts),
            updates: std::mem::take(&mut self.ui_updates),
        }
    }

    pub(crate) fn put_ui(&mut self, ui: Ui) {
        self.path = ui.path;
        self.sibling_counts = ui.siblings;
        self.hook_counts = ui.hooks;
        self.ui_seen = ui.seen;
        self.memo_counts = ui.memo;
        self.ui_updates = ui.updates;
    }

    pub(crate) fn emit_child_val(v: Value, out: &mut dyn Out) -> RResult<()> {
        crate::interp::check_children(&v)?;
        match v {
            Value::List(l) if Rc::strong_count(&l) == 1 => {
                for x in l.take_items() {
                    out.segment();
                    crate::interp::emit_last(x, out)?;
                    out.room()?;
                }
                Ok(())
            }
            Value::List(l) => {
                for x in l.read().iter() {
                    out.segment();
                    crate::interp::emit_checked(x, out)?;
                    out.room()?;
                }
                Ok(())
            }
            v => crate::interp::emit_last(v, out),
        }
    }

    pub(crate) fn emit_dyn_special(&self, v: &Value, out: &mut dyn Out) -> RResult<()> {
        let s = v.as_str().ok_or("<sp t={..}> needs a string")?;
        match self.specials.get(s) {
            Some(Value::Int(i)) => {
                out.tok(*i as u32);
                Ok(())
            }
            _ => err(format!("{:?} is not a special token of this tokenizer", s)),
        }
    }

    pub(crate) fn emit_tok_id(v: &Value, out: &mut dyn Out) -> RResult<()> {
        match v {
            Value::Int(i) => {
                out.tok(*i as u32);
                Ok(())
            }
            _ => err("<tok id> needs an int"),
        }
    }

    pub(crate) fn element_open_call(
        &mut self,
        name: &Sym,
        f: Value,
        attrs: Vec<(Sym, Value)>,
        out: &mut dyn Out,
    ) -> RResult<Option<Element>> {
        let mark = self.document_mark();
        let res = self.element_open_call_inner(name, f, attrs, out, mark);
        if res.is_err() {
            self.abort_document(mark);
        }
        res
    }

    fn element_open_call_inner(
        &mut self,
        name: &Sym,
        f: Value,
        attrs: Vec<(Sym, Value)>,
        out: &mut dyn Out,
        mark: DocumentMark,
    ) -> RResult<Option<Element>> {
        self.spend_n(COMPONENT_STEPS)?;
        let style = crate::style::compute(&self.prog.styles, name, &attrs, false, &self.ancestry)?;
        self.enter_element(name, &attrs)?;
        if style.hidden {
            out.open(Rc::new(SpanSpec {
                label: Rc::from(""),
                kind: SpanKind::Hidden,
                meta: serde_json::Value::Null,
            }));
        }
        let closes = usize::from(style.hidden) + self.open_style_box(name, &attrs, &style, false, out)?;
        Ok(Some(Element {
            closes,
            component: Some(ComponentCall {
                function: f,
                props: attrs,
            }),
            mark,
        }))
    }

    pub(crate) fn mount_open(
        &mut self,
        attrs: Vec<(Sym, Value)>,
        child_name: Option<Sym>,
        child_fn: Option<Value>,
        child_has_children: bool,
        out: &mut dyn Out,
    ) -> RResult<MountPending> {
        let mark = self.document_mark();
        let res = self.mount_open_inner(attrs, child_name, child_fn, child_has_children, out, mark);
        if res.is_err() {
            self.abort_document(mark);
        }
        res
    }

    fn mount_open_inner(
        &mut self,
        attrs: Vec<(Sym, Value)>,
        child_name: Option<Sym>,
        child_fn: Option<Value>,
        child_has_children: bool,
        out: &mut dyn Out,
        mark: DocumentMark,
    ) -> RResult<MountPending> {
        let tag: Sym = Rc::from("mount");
        if self.initializing > 0
            && attrs.iter().any(|(name, value)| {
                name.len() > 2
                    && name.starts_with("on")
                    && name.as_bytes()[2].is_ascii_uppercase()
                    && value.is_callable()
            })
        {
            return err("interactive JSX belongs in component functions, not module initializers");
        }
        // (The model and the machines it names are written as JSON.)
        attrs.iter().try_for_each(|(_, v)| crate::value::check_size(v))?;
        let style = crate::style::compute(&self.prog.styles, &tag, &attrs, true, &self.ancestry)?;
        self.enter_element(&tag, &attrs)?;
        if style.hidden {
            out.open(Rc::new(SpanSpec {
                label: Rc::from(""),
                kind: SpanKind::Hidden,
                meta: serde_json::Value::Null,
            }));
        }
        let hidden = usize::from(style.hidden);
        if self.initializing > 0 {
            return err("mounts belong in component functions, not module initializers");
        }
        let get = |k: &str| attrs.iter().find(|(n, _)| &**n == k).map(|(_, v)| v.clone());
        let key = get("key")
            .and_then(|v| v.as_str().map(str::to_owned))
            .ok_or("<Mount> needs key (a string naming the child)")?;
        let Some(name) = child_name else {
            return err(format!(
                "<Mount key={key:?}> takes exactly one component element: <Mount ...><App .../></Mount>"
            ));
        };
        if child_has_children {
            return err(format!(
                "<Mount key={key:?}>: <{name}> runs as its own instance, so it takes no children (pass data as props)"
            ));
        }
        let f = match child_fn {
            Some(Value::Func(f)) => f,
            _ => {
                return err(format!(
                    "<Mount key={key:?}>: unknown component <{name}> (import its file)"
                ));
            }
        };
        if !std::path::Path::new(f.loc.file.as_ref()).is_absolute() {
            return err("<Mount> needs a file-backed entry; render source-loaded components directly");
        }
        let machines: Vec<serde_json::Value> = match (get("machine"), get("machines")) {
            (Some(Value::Str(m)), _) => vec![serde_json::json!(&*m)],
            (_, Some(Value::List(l))) => l.read().iter().map(|v| v.to_json()).collect(),
            _ => vec![],
        };
        let persistence = match get("persistence") {
            None | Some(Value::Undef | Value::None) => None,
            Some(Value::Str(p)) if matches!(&*p, "full" | "compact" | "ephemeral") => Some(p.to_string()),
            Some(other) => {
                return err(format!(
                    "<Mount key={key:?}>: persistence must be \"full\", \"compact\", or \"ephemeral\", got {}",
                    crate::jsvalue::to_string(&other)
                ));
            }
        };
        Ok(MountPending {
            key,
            child_name: name,
            app: f.loc.file.clone(),
            entry: f.name.clone(),
            model: get("model").map(|v| v.to_json()),
            machines,
            persistence,
            hidden,
            mark,
        })
    }

    pub(crate) fn mount_close(
        &mut self,
        pending: MountPending,
        cattrs: Vec<(Sym, Value)>,
        out: &mut dyn Out,
    ) -> RResult<()> {
        let mark = pending.mark;
        let res = self.mount_close_inner(pending, cattrs, out);
        if res.is_err() {
            self.abort_document(mark);
        }
        res
    }

    fn mount_close_inner(
        &mut self,
        pending: MountPending,
        cattrs: Vec<(Sym, Value)>,
        out: &mut dyn Out,
    ) -> RResult<()> {
        let mut props = serde_json::Map::new();
        let mut callbacks = vec![];
        for (n, v) in cattrs {
            if n.len() > 2 && n.starts_with("on") && n.as_bytes()[2].is_ascii_uppercase() && v.is_callable() {
                let handler = self.handlers.len();
                self.handlers.push(v);
                let label = format!("mount:{}:{n}", pending.key);
                self.callback_decls.push(Rc::new(SpanSpec {
                    label: Rc::from(label.as_str()),
                    kind: SpanKind::Affordance,
                    meta: serde_json::json!({"name": label, "target": label, "params": [], "required_params": [], "object_param": false, "handler": handler, "props": {}}),
                }));
                callbacks.push(n.to_string());
            } else if let Some(kind) = not_json(&v) {
                return err(format!(
                    "<Mount key={:?}>: prop {n} of <{}> is {kind}; props cross to the child instance as JSON, and only onX functions (callbacks) are allowed",
                    pending.key, pending.child_name
                ));
            } else {
                props.insert(n.to_string(), v.to_wire());
            }
        }
        let meta = serde_json::json!({
            "key": pending.key,
            "app": &*pending.app,
            "entry": &*pending.entry,
            "props": props,
            "model": pending.model,
            "machines": pending.machines,
            "callbacks": callbacks,
            "persistence": pending.persistence,
        });
        self.mount_decls.push(meta.clone());
        out.open(Rc::new(SpanSpec {
            label: Rc::from("mount"),
            kind: SpanKind::Label,
            meta,
        }));
        out.close()?;
        for _ in 0..pending.hidden {
            out.close()?;
        }
        self.leave_document(pending.mark);
        Ok(())
    }

    pub(crate) fn element_open_builtin(
        &mut self,
        tag: &Sym,
        attrs: Vec<(Sym, Value)>,
        out: &mut dyn Out,
    ) -> RResult<Option<Element>> {
        let mark = self.document_mark();
        let res = self.element_open_builtin_inner(tag, attrs, out, mark);
        if res.is_err() {
            self.abort_document(mark);
        }
        res
    }

    fn element_open_builtin_inner(
        &mut self,
        tag: &Sym,
        mut attrs: Vec<(Sym, Value)>,
        out: &mut dyn Out,
        mark: DocumentMark,
    ) -> RResult<Option<Element>> {
        if self.initializing > 0
            && attrs.iter().any(|(name, value)| {
                name.len() > 2
                    && name.starts_with("on")
                    && name.as_bytes()[2].is_ascii_uppercase()
                    && value.is_callable()
            })
        {
            return err("interactive JSX belongs in component functions, not module initializers");
        }
        // (They are written as JSON in its span.)
        attrs.iter().try_for_each(|(_, v)| crate::value::check_size(v))?;
        let style = crate::style::compute(&self.prog.styles, tag, &attrs, true, &self.ancestry)?;
        self.enter_element(tag, &attrs)?;
        if style.hidden {
            out.open(Rc::new(SpanSpec {
                label: Rc::from(""),
                kind: SpanKind::Hidden,
                meta: serde_json::Value::Null,
            }));
        }
        let hidden = usize::from(style.hidden);
        // TSX: onX={handler} props become affordances "x" on this element's tokens; the
        // Destructured fields give parameter names, not JSON primitive types.
        let mut actions: Vec<(String, Value)> = vec![];
        attrs.retain(|(n, v)| {
            if n.len() > 2 && n.starts_with("on") && n.as_bytes()[2].is_ascii_uppercase() && v.is_callable() {
                if &**n != "onScroll" || !style.scrolls() {
                    actions.push((n[2..].to_lowercase(), v.clone()));
                }
                &**n == "onScroll" && style.scrolls()
            } else {
                true
            }
        });
        if !actions.is_empty() && !matches!(&**tag, "box" | "span" | "aff") {
            return err(format!(
                "on* actions are supported on <box>, <span>, <aff>, not <{}>",
                tag
            ));
        }
        let mut n_actions = 0;
        if !actions.is_empty() {
            let target = attrs
                .iter()
                .find(|(n, _)| &**n == "label")
                .map(|(_, v)| crate::jsvalue::to_string(v))
                .unwrap_or_default();
            let args_schema = attrs.iter().find(|(n, _)| &**n == "args_schema").map(|(_, v)| v);
            if args_schema.is_some_and(|schema| !matches!(schema, Value::Map(_))) {
                return err("args_schema must be a JSON schema object");
            }
            for (name, h) in &actions {
                let index = self.handlers.len();
                self.handlers.push(h.clone());
                let meta = ActionMeta {
                    name,
                    target: &target,
                    handler: h,
                    index,
                    attrs: &attrs,
                    args_schema,
                };
                let spec = self.action_span(name, |last| meta.is(last), || meta.json());
                if crate::is_harness_callback(name) {
                    self.callback_decls.push(spec);
                } else {
                    out.open(spec);
                    n_actions += 1;
                }
            }
        }
        // A protocol turn a template writes, and the run of history turns:
        // transparent label spans (no encoding
        // boundary) that sheets select, cap and drop; props travel as meta. The label
        // is outside the element's style box, so a drop box's items are the element's
        // own children: `history { max-tokens: 80win; overflow: drop-start }` drops turns.
        if matches!(&**tag, "turn" | "history") {
            let mut spec = self.label_span(tag, attrs.iter().filter(|(_, v)| travels(v)));
            // Under positional result rules, layout counts this history's results.
            if &**tag == "history" && self.prog.styles.iter().any(|r| r.sel.nth_last.is_some()) {
                let spec = Rc::make_mut(&mut spec);
                if spec.meta.is_null() {
                    spec.meta = serde_json::json!({});
                }
                spec.meta["graded"] = true.into();
            }
            out.open(spec);
            let styled = self.open_style_box(tag, &attrs, &style, false, out)?;
            return Ok(Some(Element {
                closes: 1 + hidden + styled + n_actions,
                component: None,
                mark,
            }));
        }
        let get = |k: &str| attrs.iter().find(|(n, _)| &**n == k).map(|(_, v)| v.clone());
        // A picture or a clip laid out by its model's size rule: `max-tokens` is the
        // size it is given, not a box that clips its placeholders.
        let sized = matches!(&**tag, "img" | "audio" | "video") && style.tok_size.is_none();
        let styled = if sized {
            0
        } else {
            self.open_style_box(tag, &attrs, &style, &**tag == "box", out)?
        };
        let label: Rc<str> = match get("label").or_else(|| get("name")) {
            Some(Value::Str(label)) => label.to_rc(),
            Some(label) => Rc::from(crate::jsvalue::to_string(&label)),
            None => Rc::from(""),
        };
        let spec = match &**tag {
            "text" => {
                // <text>..</text>: plain grouping, no span
                return Ok(Some(Element {
                    closes: hidden + styled + n_actions,
                    component: None,
                    mark,
                }));
            }
            // <img tok_size=N t="<|image_pad|>" src=.../>: N placeholder tokens, and the
            // image the model request sends for them. <audio> and <video> are the same
            // for a clip: the placeholder is the model's, the source says what it is.
            "img" | "audio" | "video" => {
                let t = get("t").ok_or_else(|| format!("<{tag}> needs t= (placeholder token)"))?;
                let id = self.special_id(t.as_str().unwrap_or(""))?;
                let src = get("src").and_then(|v| v.as_str().map(String::from));
                let mut meta = serde_json::json!({"img": true});
                if &**tag != "img" {
                    meta["media"] = serde_json::json!(&**tag);
                }
                let cap = style.max_tokens.and_then(|size| match size {
                    crate::emit::Size::Tokens(n) => Some(n),
                    crate::emit::Size::Window(share) => self
                        .window
                        .map(|w| (w.tokens() as u64 * share as u64 / 10_000) as usize),
                });
                // The tokens it takes. The author may state them (`tok_size`: that many
                // placeholders, the file as it is). Otherwise the model's size rule for
                // this kind of file gives them, at the size the style allows: the rule
                // the element is given (`metrics`), or the tokenizer's (`Encoder.media`).
                // With no rule, or a file the rule cannot measure, the element is not
                // laid out at a guess: `Err` says why, and its alt text stands in.
                // A video laid out by its frames is not a run of one token: its ids.
                let mut video_ids: Option<Vec<u32>> = None;
                // A bug in a size rule or its tokens (not a file that is missing or too big
                // for its max-tokens) fails the render: alt text would hide it.
                let mut broken: Option<String> = None;
                let placed: Result<usize, String> = if let Some(n) = style.tok_size {
                    let most = crate::media::MAX_LAYOUT_TOKENS;
                    (n <= most)
                        .then_some(n)
                        .ok_or_else(|| format!("its tok-size is over {most} tokens"))
                } else {
                    let rule = match get("metrics").filter(|m| !matches!(m, Value::Undef | Value::None)) {
                        Some(given) => Some(crate::media::Metrics::parse(&given.to_json())?),
                        None => self.encoder.and_then(|enc| enc.media.of(tag)),
                    };
                    let what = match &**tag {
                        "img" => "a picture",
                        "audio" => "a sound clip",
                        _ => "a video",
                    };
                    match (rule, src.as_deref()) {
                                (None, _) => Err(format!("this model's tokenizer has no size rule for {what}")),
                                (_, None) => Err(format!("<{tag}> has no src")),
                                (
                                    Some(
                                        rule @ (crate::media::Metrics::Grid { .. }
                                        | crate::media::Metrics::Fixed { .. }
                                        | crate::media::Metrics::Shape { .. }
                                        | crate::media::Metrics::Patches { .. }
                                        | crate::media::Metrics::Lines { .. }
                                        | crate::media::Metrics::OvisGrid { .. }),
                                    ),
                                    Some(src),
                                )
                                    if &**tag == "img" =>
                                {
                                    crate::media::natural_size(src).and_then(|natural| {
                                        let placed = crate::media::fit(&rule, natural, cap, style.min_tokens, style.object_fit)
                                            .ok_or_else(|| "it does not fit its max-tokens".to_string())?;
                                        meta["natural"] = serde_json::json!([natural.0, natural.1]);
                                        if let Some((w, h)) = placed.size {
                                            meta["size"] = serde_json::json!([w, h]);
                                        }
                                        Ok(placed.tokens)
                                    })
                                }
                                (Some(rule @ crate::media::Metrics::Rate { .. }), Some(src)) if &**tag == "audio" => {
                                    crate::media::clip_length_ms(src).and_then(|length| {
                                        let placed = crate::media::fit_clip(&rule, length, cap)
                                            .ok_or_else(|| "it does not fit its max-tokens".to_string())?;
                                        if let Some(keep) = placed.keep_ms {
                                            meta["clip"] = serde_json::json!({"ms": keep, "from_end": style.overflow == crate::style::Overflow::ClipStart});
                                        }
                                        Ok(placed.tokens)
                                    })
                                }
                                // A video as timed frames: nothing to resize (the file goes as it
                                // is), so the count is the processor's and a cap under it means
                                // the video is not shown.
                                (Some(rule @ crate::media::Metrics::Frames { .. }), Some(src)) if &**tag == "video" => {
                                    crate::media::video_info(src).and_then(|video| {
                                        let placed = crate::media::fit_video(&rule, video)
                                            .ok_or_else(|| "its processor would not take this video".to_string())?;
                                        let crate::media::Metrics::Frames { open, close, .. } = &rule else { unreachable!() };
                                        let (open, close) = (self.special_id(open)?, self.special_id(close)?);
                                        let enc = self.encoder.ok_or("a video is laid out with its model's tokenizer")?;
                                        let mut ids = vec![];
                                        for stamp in &placed.stamps {
                                            ids.extend(enc.try_encode_run(stamp, true, false)?);
                                            ids.push(open);
                                            ids.extend(std::iter::repeat_n(id, placed.cells));
                                            ids.push(close);
                                        }
                                        if cap.is_some_and(|cap| ids.len() > cap) {
                                            return Err(format!("it takes {} tokens, over its max-tokens (show it as frames to size it)", ids.len()));
                                        }
                                        video_ids = Some(ids);
                                        Ok(0)
                                    })
                                }
                                // A tiled picture: markers and runs of cells, the file sent at the
                                // size laid out.
                                (
                                    Some(
                                        rule @ (crate::media::Metrics::Tiles { .. }
                                        | crate::media::Metrics::Rows { .. }
                                        | crate::media::Metrics::DynTiles { .. }
                                        | crate::media::Metrics::Canvas { .. }),
                                    ),
                                    Some(src),
                                )
                                    if &**tag == "img" =>
                                {
                                    crate::media::natural_size(src).and_then(|natural| {
                                        let laid = match &rule {
                                            crate::media::Metrics::Rows { .. } => crate::media::rows_layout(&rule, natural, cap),
                                            crate::media::Metrics::DynTiles { .. } => crate::media::dyntiles_layout(&rule, natural, cap),
                                            crate::media::Metrics::Canvas { .. } => crate::media::canvas_layout(&rule, natural, cap),
                                            _ => crate::media::tiles_layout(&rule, natural, cap),
                                        };
                                        let (pieces, size) = laid
                                            .ok_or_else(|| "it does not fit its max-tokens".to_string())?;
                                        let mut ids = vec![];
                                        for piece in &pieces {
                                            match piece {
                                                crate::media::Piece::Marker(name) => ids.push(self.special_id(name)?),
                                                crate::media::Piece::Cells(n) => ids.extend(std::iter::repeat_n(id, *n)),
                                                crate::media::Piece::Run(name, n) => {
                                                    let run = self.special_id(name)?;
                                                    ids.extend(std::iter::repeat_n(run, *n))
                                                }
                                            }
                                        }
                                        meta["natural"] = serde_json::json!([natural.0, natural.1]);
                                        if let Some((w, h)) = size {
                                            meta["size"] = serde_json::json!([w, h]);
                                        }
                                        video_ids = Some(ids);
                                        Ok(0)
                                    })
                                }
                                (Some(rule @ crate::media::Metrics::Named { .. }), Some(src)) if &**tag == "img" => {
                                    crate::media::natural_size(src).and_then(|natural| {
                                        let mut fail = |why: String| {
                                            broken = Some(why.clone());
                                            why
                                        };
                                        let pieces = crate::media::named_layout(&rule, natural, cap)
                                            .map_err(&mut fail)?
                                            .ok_or_else(|| "it does not fit its max-tokens".to_string())?;
                                        let enc = self
                                            .encoder
                                            .ok_or_else(|| fail("a picture is laid out with its model's tokenizer".into()))?;
                                        let mut ids = vec![];
                                        for piece in &pieces {
                                            match piece {
                                                crate::media::Piece::Cells(n) => ids.extend(std::iter::repeat_n(id, *n)),
                                                crate::media::Piece::Marker(name) | crate::media::Piece::Run(name, _) => {
                                                    let n = crate::media::piece_tokens(piece);
                                                    if let Some(text) = name.strip_prefix("text:") {
                                                        for _ in 0..n {
                                                            ids.extend(enc.try_encode_run(text, true, false).map_err(&mut fail)?);
                                                        }
                                                    } else {
                                                        // An added token, or one of the vocabulary's own (a line end, `Ċ`).
                                                        let token = self.special_id(name).ok().or_else(|| enc.token_id(name)).ok_or_else(|| {
                                                            fail(format!("the picture's marker {name:?} is not a token of this model"))
                                                        })?;
                                                        ids.extend(std::iter::repeat_n(token, n));
                                                    }
                                                }
                                            }
                                        }
                                        meta["natural"] = serde_json::json!([natural.0, natural.1]);
                                        video_ids = Some(ids);
                                        Ok(0)
                                    })
                                }
                                (Some(_), Some(_)) => Err(format!("this model's size rule is not one for {what}")),
                            }
                };
                if let Some(why) = broken {
                    return err(format!("<{tag}>: {why}"));
                }
                match placed {
                    Ok(n) => {
                        let ids = video_ids.unwrap_or_else(|| vec![id; n]);
                        meta["tok_size"] = serde_json::json!(ids.len());
                        // The token a server that expands the file itself is sent.
                        meta["placeholder"] = serde_json::json!(id);
                        if let Some(src) = src {
                            meta["src"] = serde_json::Value::String(src);
                        }
                        out.open(Rc::new(SpanSpec {
                            label,
                            kind: SpanKind::Label,
                            meta,
                        }));
                        for id in ids {
                            out.tok(id);
                        }
                        out.close()?;
                    }
                    // Not shown: its alt text stands in, as on a page, and the span says
                    // why (a run reports it). Its file is not sent.
                    Err(why) => {
                        let alt = get("alt")
                            .and_then(|v| v.as_str().map(String::from))
                            .unwrap_or_else(|| {
                                match &**tag {
                                    "img" => "[picture not shown]",
                                    "audio" => "[sound clip not played]",
                                    _ => "[video not shown]",
                                }
                                .to_string()
                            });
                        out.open(Rc::new(SpanSpec {
                            label,
                            kind: SpanKind::Label,
                            meta: serde_json::json!({"not_shown": why, "media": &**tag}),
                        }));
                        out.text(&alt);
                        out.close()?;
                    }
                }
                for _ in 0..hidden + styled + n_actions {
                    out.close()?;
                }
                self.leave_document(mark);
                return Ok(None);
            }
            // Props other than label/name travel as meta (a template adapter's `protocol` span).
            "span" => {
                let props = attrs.iter().filter(|(n, _)| !matches!(&**n, "label" | "name"));
                self.label_span(&label, props.filter(|(_, v)| travels(v)))
            }
            "aff" => {
                // Keys the runtime writes (a handler's index, an image, a scroll's layout).
                let own = |k: &str| matches!(k, "handler" | "img" | "scroll_max" | "projected_tool");
                if let Some((k, _)) = attrs.iter().find(|(k, _)| own(k)) {
                    return err(format!(
                        "<aff {k}=>: `{k}` is set by the runtime, not by an attribute (a handler is an on* prop)"
                    ));
                }
                self.action_span(
                    &label,
                    |last| attrs_are_json(attrs.iter(), last),
                    || attrs_json(attrs.iter()).into(),
                )
            }
            "box" => {
                return Ok(Some(Element {
                    closes: hidden + styled + n_actions,
                    component: None,
                    mark,
                }));
            }
            other => return err(format!("unknown builtin <{}>", other)),
        };
        out.open(spec);
        Ok(Some(Element {
            closes: 1 + hidden + styled + n_actions,
            component: None,
            mark,
        }))
    }
    /// The span of a turn, of the history or of a `<span>`, whose attributes travel as its
    /// metadata. A conversation has many turns and few kinds of them, so a span that says the same
    /// as one of the last few made is that one.
    fn label_span<'a>(
        &mut self,
        label: &Rc<str>,
        attrs: impl Iterator<Item = &'a (Sym, Value)> + Clone,
    ) -> Rc<SpanSpec> {
        const LAST: usize = 8;
        let says = |span: &SpanSpec| match span.meta.is_null() {
            true => attrs.clone().next().is_none(),
            false => attrs_are_json(attrs.clone(), &span.meta),
        };
        let mut reads = self.reads.as_ref().map(|reads| reads.borrow_mut());
        let last = reads.as_mut().map_or(&mut self.label_spans, |reads| &mut reads.labels);
        if let Some(span) = last.iter().rev().find(|span| *span.label == **label && says(span)) {
            return span.clone();
        }
        let meta = attrs_json(attrs);
        let span = Rc::new(SpanSpec {
            label: label.clone(),
            kind: SpanKind::Label,
            meta: if meta.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::Object(meta)
            },
        });
        if last.len() == LAST {
            last.remove(0);
        }
        last.push(span.clone());
        span
    }

    /// The span of an action, or of the `<aff>` that offers it, whose metadata `json` writes. An
    /// agent mostly offers the same actions from render to render, so the span at the same place in
    /// its last render is used again when its metadata still `is` the one to write.
    fn action_span(
        &mut self,
        label: &str,
        is: impl FnOnce(&serde_json::Value) -> bool,
        json: impl FnOnce() -> serde_json::Value,
    ) -> Rc<SpanSpec> {
        let make = || {
            Rc::new(SpanSpec {
                label: Rc::from(label),
                kind: SpanKind::Affordance,
                meta: json(),
            })
        };
        let Some(reads) = &self.reads else {
            return make();
        };
        let last = &mut reads.borrow_mut().actions;
        let at = self.action_spans;
        self.action_spans += 1;
        if let Some(span) = last.get(at)
            && *span.label == *label
            && is(&span.meta)
        {
            return span.clone();
        }
        let span = make();
        match last.get_mut(at) {
            Some(place) => *place = span.clone(),
            None => last.push(span.clone()),
        }
        span
    }

    pub(crate) fn element_close(
        &mut self,
        element: Element,
        children: Option<Value>,
        out: &mut dyn Out,
    ) -> RResult<()> {
        let mark = element.mark;
        let result = self.element_close_inner(element, children, out);
        if result.is_err() {
            self.abort_document(mark);
        }
        result
    }
    fn element_close_inner(&mut self, element: Element, children: Option<Value>, out: &mut dyn Out) -> RResult<()> {
        if let Some(ComponentCall {
            function: f,
            props: attrs,
        }) = element.component
        {
            let mut props: Map = attrs.into_iter().collect();
            if let Some(children) = children {
                props.insert(Rc::from("children"), children);
            }
            let props = Value::map(props);
            if super::profiling()
                && let Value::Func(function) = &f
            {
                super::profile_props(&function.name, self.path.text().to_string(), &props);
            }
            self.template_actions.push(vec![]);
            let value = self.call_value(&f, vec![props]);
            let actions = self.template_actions.pop().unwrap_or_default();
            let value = value?;
            // A template app offers its screen's actions however it wrote the screen: those its
            // output does not carry follow it, zero-width (`turns::screen_actions`). A component
            // that offered none has nothing to look for in its output.
            let missing: Vec<_> = if actions.is_empty() {
                vec![]
            } else {
                crate::interp::check_children(&value)?;
                let mut carried = crate::hash::HashSet::default();
                crate::turns::handlers_in(&value, &mut carried);
                actions
                    .into_iter()
                    .filter(|s| carried.insert(s.meta["handler"].as_u64().unwrap_or(u64::MAX)))
                    .collect()
            };
            if element.closes > 0 {
                Self::emit_child_val(value, out)?;
            } else {
                emit_owned(value, out)?;
            }
            if !missing.is_empty() {
                let marks = Value::Frag(Rc::new(vec![Item::Tokens(
                    Rc::from(Vec::<u32>::new()),
                    Rc::from(missing),
                )]));
                emit_child(&marks, out)?;
            }
        } else if let Some(children) = children {
            emit_owned(children, out)?;
        }
        for _ in 0..element.closes {
            out.close()?;
        }
        self.leave_document(element.mark);
        Ok(())
    }

    fn special_id(&self, s: &str) -> RResult<u32> {
        match self.specials.get(s) {
            Some(Value::Int(i)) => Ok(*i as u32),
            _ => err(format!("{:?} is not an added token", s)),
        }
    }

    pub(super) fn scroll(&mut self, a: Vec<Value>) -> RResult<Value> {
        let setter = a.first().ok_or("missing scroll state")?;
        let Value::Setter(key) = setter else {
            return err("invalid scroll state");
        };
        let max = match a.get(2) {
            Some(Value::Int(n)) if *n >= 0 => *n,
            _ => return err("missing captured scroll bounds"),
        };
        let by = match a.get(3).map(|v| get_attr(v, "by")).transpose()?.unwrap_or(Value::Undef) {
            Value::Int(n) => n,
            Value::Float(n) if n.is_finite() && n.fract() == 0.0 && n >= i64::MIN as f64 && n < i64::MAX as f64 => {
                n as i64
            }
            _ => return err("scroll expects {by: integer}"),
        };
        if self.live_ui.as_ref().is_some_and(|ui| !ui.borrow().contains_key(key)) {
            return Ok(Value::Undef);
        }
        let current = self
            .live_ui
            .as_ref()
            .and_then(|ui| ui.borrow().get(key).cloned())
            .or_else(|| self.ui_updates.get(key).cloned())
            .or_else(|| self.ui_seen.get(key).cloned())
            .or_else(|| self.ui_value(key));
        let old = match current {
            Some(Value::Int(n)) => n.clamp(0, max),
            _ => 0,
        };
        let offset = (old as i128 + by as i128).clamp(0, max as i128) as i64;
        self.call_value(setter, vec![Value::Int(offset)])?;
        if let Some(callback) = a.get(1).filter(|f| f.is_callable()) {
            self.call_value(
                callback,
                vec![Value::from_json(&serde_json::json!({"by":offset-old,"offset":offset}))],
            )?;
        }
        Ok(Value::Int(offset))
    }
}
