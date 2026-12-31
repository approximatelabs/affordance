//! Host requests and Promise-facing platform operations.
use crate::interp::{Interp, SUSPEND};
use crate::value::Value;
use serde::{Deserialize, Serialize};
use serde_json::Value as J;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
/// What a handler asks of its instance or host: one effect.
pub enum Request {
    /// A harness API the host or the instance serves (`machine:<role>`, `send`, `store.*`, `wait`, ...).
    Call {
        /// The API's name: `model`, `dispatch`, `wait`, `send`, `store.get`, `machine:<role>`, ...
        app: String,
        /// Its arguments.
        args: J,
        /// The `AbortSignal` the call was given (`{signal}`), by its id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signal: Option<u64>,
    },
    /// The instance's clock (`harness.now()`).
    Now,
    /// The next number of the instance's random sequence (`harness.random()`).
    Random,
    /// Stop the instance (`harness.stop(value)`).
    Stop {
        /// What it stops with.
        value: J,
    },
    /// `harness.render(<App/>)`: a fragment laid out to exact ids for the instance's model, with
    /// the spans that say how to read the reply (`protocol`) and what it may call (affordances).
    /// The outcome is `{text, reasoning, calls}`. `options`: the call's `{max_new, sampling, tag,
    /// priority}` (see `runtime::GenOptions`).
    Render {
        /// The view laid out: its exact token ids.
        ids: Vec<u32>,
        /// The spans that read the reply: the protocol and the actions it may call.
        spans: Vec<crate::emit::Span>,
        #[serde(default)]
        /// The call's options.
        options: J,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", content = "value", rename_all = "snake_case")]
/// How a request ended.
pub enum Outcome {
    /// Its result.
    Ok(J),
    /// Why it failed; a typed error keeps its name (`AbortError: ...`).
    Error(String),
    /// A structured error carrying a stable machine-readable `code` (exposed as `error.code`
    /// in TSX) alongside its JS error class `name` and human-readable `message`.
    CodedError {
        /// Error class name (for example `"ModelError"`).
        name: String,
        /// Stable machine-readable failure code (for example `"malformed_reply"`).
        code: String,
        /// Human-readable message.
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
/// A request with its outcome, once it has one: an entry of a handler's transcript.
pub struct Effect {
    /// What was asked.
    pub request: Request,
    /// How it ended; none while it is outstanding.
    pub outcome: Option<Outcome>,
    /// Outcome arrival order when delivering a complete transcript.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled: Option<u64>,
}

/// One `"abort"` listener registered on an `AbortSignal`. `key` identifies the user callback for
/// deduplication and `removeEventListener`; `invoke` calls it with `this` and the abort event.
#[derive(Debug, Clone)]
pub struct SignalListener {
    pub key: Value,
    pub invoke: Value,
}

/// The `AbortSignal`s of one instance (the browser's `AbortController`): a counter naming each
/// new signal, and the aborted ones with their reasons (`{reason?}`; none: the default
/// `AbortError`; `{timeout: true}`: `TimeoutError`). Deterministic like the clock and the random
/// state: a handler creates and aborts signals in its own code, so replaying it does the same.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Signals {
    /// The id the next signal gets.
    pub next: u64,
    /// The aborted signals, each with `{reason?}` or `{timeout: true}`.
    pub aborted: std::collections::BTreeMap<u64, J>,
    /// Derived signal edges (`source -> dependents`) created by `AbortSignal.any`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub links: std::collections::BTreeMap<u64, Vec<u64>>,
    /// Active deadlines (`signal_id -> at_ms`) created by `AbortSignal.timeout(ms)`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub timeouts: std::collections::BTreeMap<u64, i64>,
    /// Signals aborted since the instance last took them (it aborts the calls bound to them).
    #[serde(skip)]
    pub fresh: Vec<u64>,
    /// Signal ids whose timeout timers may need to be emitted by the instance.
    #[serde(skip)]
    pub fresh_timers: Vec<u64>,
    /// Registered `"abort"` listeners per signal id.
    #[serde(skip)]
    pub listeners: std::collections::BTreeMap<u64, Vec<SignalListener>>,
}

impl PartialEq for Signals {
    fn eq(&self, other: &Self) -> bool {
        self.next == other.next
            && self.aborted == other.aborted
            && self.links == other.links
            && self.timeouts == other.timeouts
    }
}

impl Signals {
    /// Abort `id` and all its un-aborted transitive `AbortSignal.any` dependents with `reason`.
    /// Returns every newly aborted signal id in propagation order.
    pub fn abort(&mut self, id: u64, reason: J) -> Vec<u64> {
        let mut newly = vec![];
        if id >= self.next || self.aborted.contains_key(&id) {
            return newly;
        }
        let mut queue = std::collections::VecDeque::from([id]);
        while let Some(cur) = queue.pop_front() {
            if cur >= self.next || self.aborted.contains_key(&cur) {
                continue;
            }
            self.aborted.insert(cur, reason.clone());
            self.timeouts.remove(&cur);
            self.fresh.push(cur);
            newly.push(cur);
            if let Some(children) = self.links.remove(&cur) {
                queue.extend(children);
            }
        }
        newly
    }

    /// Create a composite signal that aborts when any signal in `ids` aborts (`AbortSignal.any`).
    pub fn create_any(&mut self, ids: &[u64]) -> Result<u64, String> {
        for &src in ids {
            if src >= self.next {
                return Err("TypeError: AbortSignal.any expects AbortSignal values".into());
            }
        }
        let n = self.next;
        self.next += 1;
        for &src in ids {
            if let Some(reason) = self.aborted.get(&src).cloned() {
                self.aborted.insert(n, reason);
                return Ok(n);
            }
        }
        for &src in ids {
            let deps = self.links.entry(src).or_default();
            if !deps.contains(&n) {
                deps.push(n);
            }
        }
        Ok(n)
    }

    /// Create a signal that aborts with `TimeoutError` at `at_ms` (`AbortSignal.timeout`).
    pub fn create_timeout(&mut self, at_ms: i64) -> u64 {
        let n = self.next;
        self.next += 1;
        self.timeouts.insert(n, at_ms);
        self.fresh_timers.push(n);
        n
    }

    /// Register an `"abort"` listener on an un-aborted signal, ignoring duplicates.
    pub fn add_listener(&mut self, id: u64, listener: SignalListener) {
        if id >= self.next || self.aborted.contains_key(&id) {
            return;
        }
        let list = self.listeners.entry(id).or_default();
        if list
            .iter()
            .any(|existing| crate::jsvalue::strict_eq(&existing.key, &listener.key))
        {
            return;
        }
        list.push(listener);
        self.fresh_timers.push(id);
    }

    /// Remove a registered `"abort"` listener from `id`.
    pub fn remove_listener(&mut self, id: u64, key: &Value) {
        if let Some(list) = self.listeners.get_mut(&id) {
            if let Some(pos) = list
                .iter()
                .position(|existing| crate::jsvalue::strict_eq(&existing.key, key))
            {
                list.remove(pos);
            }
            if list.is_empty() {
                self.listeners.remove(&id);
            }
        }
    }

    /// Pop the next queued listener for `id` (used during synchronous dispatch so a listener may
    /// remove a later listener on the same signal).
    pub fn pop_listener(&mut self, id: u64) -> Option<SignalListener> {
        let list = self.listeners.get_mut(&id)?;
        let item = if list.is_empty() { None } else { Some(list.remove(0)) };
        if list.is_empty() {
            self.listeners.remove(&id);
        }
        item
    }

    /// Expire all timeout signals whose deadline is at or before `now_ms`, returning triggered
    /// `(signal_id, listeners)` in deterministic id order.
    pub fn expire_timeouts(&mut self, now_ms: i64) -> Vec<(u64, Vec<SignalListener>)> {
        let due: Vec<u64> = self
            .timeouts
            .iter()
            .filter(|(_, at)| **at <= now_ms)
            .map(|(id, _)| *id)
            .collect();
        let mut fired = vec![];
        for tid in due {
            for sid in self.abort(tid, serde_json::json!({"timeout": true})) {
                if let Some(list) = self.listeners.remove(&sid)
                    && !list.is_empty()
                {
                    fired.push((sid, list));
                }
            }
        }
        fired
    }

    /// Error text for a call rejected by an aborted signal (`TimeoutError` or `AbortError`).
    pub fn abort_error(&self, id: u64) -> &'static str {
        if self
            .aborted
            .get(&id)
            .is_some_and(|v| v.get("timeout") == Some(&J::Bool(true)))
        {
            TIMED_OUT
        } else {
            ABORTED
        }
    }

    /// True if `src` or any transitive dependent of `src` via `links` satisfies `pred`.
    fn reaches(&self, src: u64, pred: impl Fn(u64) -> bool) -> bool {
        let mut stack = vec![src];
        let mut seen = std::collections::HashSet::new();
        while let Some(cur) = stack.pop() {
            if !seen.insert(cur) {
                continue;
            }
            if pred(cur) {
                return true;
            }
            if let Some(children) = self.links.get(&cur) {
                stack.extend(children.iter().copied());
            }
        }
        false
    }

    /// Deadlines of timeout signals currently observed by `observed` open calls or by listeners.
    pub fn active_timers(&self, observed: impl IntoIterator<Item = u64>) -> Vec<i64> {
        if self.timeouts.is_empty() {
            return vec![];
        }
        let obs: std::collections::HashSet<u64> = observed.into_iter().collect();
        self.timeouts
            .iter()
            .filter(|&(&tid, _)| self.reaches(tid, |s| obs.contains(&s) || self.listeners.contains_key(&s)))
            .map(|(_, &at)| at)
            .collect()
    }

    /// Deadlines of timeout signals that can abort `target` (itself or through `AbortSignal.any`).
    pub fn timers_for(&self, target: u64) -> Vec<i64> {
        if self.timeouts.is_empty() {
            return vec![];
        }
        self.timeouts
            .iter()
            .filter(|&(&tid, _)| self.reaches(tid, |s| s == target))
            .map(|(_, &at)| at)
            .collect()
    }

    /// True when at least one pending timeout signal can trigger a registered `"abort"` listener.
    pub fn has_listening_timeout(&self) -> bool {
        !self.listeners.is_empty()
            && self
                .timeouts
                .keys()
                .any(|&tid| self.reaches(tid, |s| self.listeners.contains_key(&s)))
    }
}

/// What an aborted call rejects with.
pub(crate) const ABORTED: &str = "AbortError: This operation was aborted";
/// What a timed-out call rejects with.
pub(crate) const TIMED_OUT: &str = "TimeoutError: The operation timed out";

pub use crate::microtasks::Promise;
pub(crate) use crate::microtasks::{Combinator, Rejection, Settle};

#[derive(Debug, Clone)]
/// A handler's transcript of requests: recorded as it runs, or checked against as it replays.
pub struct Effects {
    /// The requests in order, with the outcomes known so far.
    pub slots: Vec<Effect>,
    /// The index the next request takes.
    pub cursor: usize,
    base: usize,
}
impl Effects {
    /// A transcript to replay against `slots`.
    pub fn new(slots: Vec<Effect>) -> Self {
        Self {
            slots,
            cursor: 0,
            base: 0,
        }
    }
    pub(crate) fn resume(base: usize) -> Self {
        Self {
            slots: vec![],
            cursor: base,
            base,
        }
    }
    pub(crate) fn register(&mut self, request: Request) -> Result<usize, String> {
        let i = self.cursor;
        if let Some(slot) = self.slots.get(i - self.base) {
            if slot.request != request {
                return Err(format!("effect transcript diverged at request {i}"));
            }
        } else {
            self.slots.push(Effect {
                request,
                outcome: None,
                settled: None,
            });
        }
        self.cursor += 1;
        Ok(i)
    }
}

impl Interp<'_> {
    /// `async` calls return promises inside an effectful handler.
    /// Elsewhere (render, plain `act`) they run synchronously and return their value.
    pub(crate) fn async_active(&self) -> bool {
        self.acting && self.effects.is_some()
    }

    pub(crate) fn run_async(
        &mut self,
        body: impl FnOnce(&mut Self, Rc<Promise>) -> Result<Value, String>,
    ) -> Result<Value, String> {
        let target = Promise::pending();
        let result = body(self, target.clone());
        self.complete_call(&target, result);
        Ok(Value::Promise(target))
    }
    /// A started body returns its own promise; native calls and binding failures finish here.
    pub(crate) fn complete_call(&mut self, target: &Rc<Promise>, result: Result<Value, String>) {
        match result {
            Ok(Value::Promise(value)) if Rc::ptr_eq(&value, target) => {}
            Ok(value) => self
                .realm
                .as_ref()
                .expect("execution realm")
                .borrow_mut()
                .resolve(self.task, target, value),
            Err(text) if text == SUSPEND => {}
            Err(text) => {
                let reason = self.caught(&text);
                self.realm
                    .as_ref()
                    .expect("execution realm")
                    .borrow_mut()
                    .settle(target, Settle::Err(Rejection { text, reason }));
            }
        }
    }
    pub(crate) fn promise_method(&mut self, p: &Value, name: &str, args: Vec<Value>) -> Result<Value, String> {
        if !self.async_active() {
            return Err(format!("promise.{name} needs a handler"));
        }
        let Value::Promise(source) = p else { unreachable!() };
        let f = args.first().cloned().filter(Value::is_callable);
        let g = args.get(1).cloned().filter(Value::is_callable);
        let callback = match name {
            "then" => crate::microtasks::Reaction::Then(f, g),
            "catch" => crate::microtasks::Reaction::Then(None, f),
            _ => crate::microtasks::Reaction::Finally(f),
        };
        Ok(Value::Promise(self.realm().borrow_mut().react(
            self.task,
            source.clone(),
            callback,
        )))
    }
    pub(crate) fn realm(&mut self) -> crate::microtasks::Realm {
        if self.realm.is_none() {
            let realm = crate::microtasks::Queue::new();
            realm.borrow_mut().begin(self.task, self.run);
            self.realm = Some(realm);
        }
        let realm = self.realm.as_ref().unwrap().clone();
        if !realm.borrow().groups.contains_key(&self.task) {
            realm.borrow_mut().begin(self.task, self.run);
        }
        realm
    }
    pub(crate) fn promise_combinator(&mut self, kind: Combinator, input: &Value) -> Value {
        match crate::interp::iterate(input) {
            Ok(values) => {
                let realm = self.realm();
                Value::Promise(realm.borrow_mut().combine(self.task, kind, values))
            }
            Err(text) => {
                let reason = self.caught(&text);
                Value::Promise(Promise::settled(Settle::Err(Rejection { text, reason })))
            }
        }
    }
    pub(crate) fn promise_resolve(&mut self, value: Value) -> Value {
        let realm = self.realm();
        Value::Promise(realm.borrow_mut().promise(self.task, value))
    }
    pub(crate) fn resolve_promise(&mut self, value: &Value) -> Result<Value, String> {
        let Value::Promise(p) = value else {
            return Ok(value.clone());
        };
        // Rendering and synchronous source helpers do not retain a suspended native stack.
        // Handler awaits are suspension instructions and never enter this path.
        if !self.async_active()
            && let Some(realm) = self.realm.clone()
        {
            while realm.borrow_mut().next_task() == Some(self.task) {
                if let Err(e) = crate::microtasks::Queue::native(&realm, self.task) {
                    if realm.borrow().fuel > crate::interp::FUEL {
                        self.out_of_fuel = true;
                    }
                    return Err(e);
                }
            }
        }
        p.handled.set(true);
        match p.completed() {
            Some(Settle::Ok(value)) => Ok(value),
            Some(Settle::Err(error)) => {
                self.thrown_text = error.text.clone();
                self.thrown = Some(error.reason);
                Err(error.text)
            }
            _ => Err(SUSPEND.into()),
        }
    }
    pub(crate) fn error_object(&self, e: &str) -> Value {
        crate::microtasks::error(e).reason
    }

    /// A machine call, `call(args, {signal}?)`, on the machine `role` ("": the instance's first).
    pub(crate) fn machine_call(&mut self, role: Value, args: Vec<Value>) -> Result<Value, String> {
        let mut args = args.into_iter();
        let call = args.next().unwrap_or(Value::None);
        let options = args.next().unwrap_or(Value::Undef);
        self.harness_method("machine.call", vec![call, role, options])
    }

    pub(crate) fn harness_method(&mut self, name: &str, args: Vec<Value>) -> Result<Value, String> {
        if !self.acting {
            return Err(format!("harness.{name} is an effect and may only run in a handler"));
        }
        let check_wire = |arg: &Value| -> Result<(), String> {
            match crate::value::check_graph(arg, 128) {
                Ok(()) => Ok(()),
                Err(crate::value::GraphFault::Cycle) => Err(
                    "TypeError: Converting circular structure to JSON (a value that contains itself cannot be sent to the host)".into(),
                ),
                Err(crate::value::GraphFault::Deep) => {
                    Err("RangeError: a value sent to the host nests at most 128 levels".into())
                }
                Err(crate::value::GraphFault::Large) => Err(crate::value::too_large()),
            }
        };
        let a0 = args.first().cloned().unwrap_or(Value::None);
        // The abort signals under `AbortController` (`web.tsx`): synchronous, the instance's own.
        let id = || match &a0 {
            Value::Int(n) if *n >= 0 => Ok(*n as u64),
            _ => Err(format!("harness.{name} expects a signal id")),
        };
        match name {
            "signal.create" => {
                let n = self.signals.next;
                self.signals.next += 1;
                return Ok(Value::Int(n as i64));
            }
            "signal.abort" => {
                let n = id()?;
                if n < self.signals.next && !self.signals.aborted.contains_key(&n) {
                    let reason = match args.get(1) {
                        None | Some(Value::Undef) => serde_json::json!({}),
                        Some(r) => {
                            check_wire(r)?;
                            serde_json::json!({"reason": r.to_wire()})
                        }
                    };
                    let newly = self.signals.abort(n, reason);
                    for sid in newly {
                        while let Some(listener) = self.signals.pop_listener(sid) {
                            self.call_value(&listener.invoke, vec![])?;
                        }
                    }
                }
                return Ok(Value::Undef);
            }
            "signal.state" => {
                let n = id()?;
                return Ok(self.signals.aborted.get(&n).map_or(Value::None, Value::from_json));
            }
            "signal.any" => {
                let ids: Vec<u64> = match &a0 {
                    Value::List(list) => list
                        .read()
                        .iter()
                        .map(|v| match v {
                            Value::Int(n) if *n >= 0 => Ok(*n as u64),
                            _ => Err("TypeError: AbortSignal.any expects AbortSignal values".into()),
                        })
                        .collect::<Result<Vec<u64>, String>>()?,
                    _ => return Err("TypeError: AbortSignal.any expects an iterable of AbortSignals".into()),
                };
                let n = self.signals.create_any(&ids)?;
                return Ok(Value::Int(n as i64));
            }
            "signal.timeout" => {
                let ms: u64 = match &a0 {
                    Value::Int(n) if *n >= 0 => *n as u64,
                    Value::Float(f) if f.is_finite() && *f >= 0.0 => f.trunc().min(i64::MAX as f64) as u64,
                    _ => {
                        return Err(
                            "TypeError: AbortSignal.timeout expects a non-negative finite number of milliseconds"
                                .into(),
                        );
                    }
                };
                let clock = self.services.map_or(0, |(c, _)| c);
                let at_ms = clock.saturating_add(ms.min(i64::MAX as u64) as i64);
                let n = self.signals.create_timeout(at_ms);
                return Ok(Value::Int(n as i64));
            }
            "signal.listen" => {
                let n = id()?;
                let Some(key) = args.get(1).cloned().filter(Value::is_callable) else {
                    return Ok(Value::Undef);
                };
                let Some(invoke) = args.get(2).cloned().filter(Value::is_callable) else {
                    return Ok(Value::Undef);
                };
                self.signals.add_listener(n, SignalListener { key, invoke });
                return Ok(Value::Undef);
            }
            "signal.unlisten" => {
                let n = id()?;
                if let Some(key) = args.get(1) {
                    self.signals.remove_listener(n, key);
                }
                return Ok(Value::Undef);
            }
            _ => {}
        }
        // What goes to the host is JSON: a value that contains itself cannot be sent.
        for arg in &args {
            check_wire(arg)?;
        }
        // `{signal}` in a call's options: its id goes with the request. A call whose signal is
        // already aborted is never issued; it rejects at once, as `fetch` does.
        let options_at = match name {
            "model" if matches!(a0, Value::None | Value::Undef | Value::Frag(_)) => 1,
            "model" => 0,
            "machine.call" => 2,
            _ => usize::MAX,
        };
        let signal = match args.get(options_at).map(|o| crate::interp::get_attr(o, "signal")) {
            None | Some(Err(_)) | Some(Ok(Value::Undef | Value::None)) => None,
            Some(Ok(s)) => match crate::interp::get_attr(&s, "__signal") {
                Ok(Value::Int(n)) if n >= 0 && (n as u64) < self.signals.next => Some(n as u64),
                _ => return Err("TypeError: the signal option must be an AbortSignal".into()),
            },
        };
        if let Some(n) = signal
            && self.signals.aborted.contains_key(&n)
        {
            let err = self.signals.abort_error(n);
            return Ok(Value::Promise(Promise::settled(Settle::Err(Rejection {
                text: err.into(),
                reason: self.error_object(err),
            }))));
        }
        // The options as sent: the signal by its id.
        let with_signal = |mut options: J| {
            if let (Some(n), J::Object(o)) = (signal, &mut options) {
                o.insert("signal".into(), n.into());
            }
            options
        };
        // Platform APIs the host serves, and machine calls: each is one named request.
        let host = |name: &str, args: J| Request::Call {
            app: name.to_owned(),
            args,
            signal: None,
        };
        let request = match name {
            // `harness.send(to, payload, {event?, priority?, coalesce?})`: the event the receiver
            // gets (default `message`), optional `"immediate"` priority and coalesce key.
            "send" => {
                let mut r =
                    serde_json::json!({"to": a0.to_wire(), "payload": args.get(1).unwrap_or(&Value::None).to_wire()});
                if let Some(opts) = args.get(2).map(Value::to_wire) {
                    if let Some(e) = opts.get("event").filter(|e| e.is_string()) {
                        r["event"] = e.clone();
                    }
                    if let Some(p) = opts.get("priority").filter(|p| !p.is_null()) {
                        r["priority"] = p.clone();
                    }
                    if let Some(c) = opts.get("coalesce").filter(|c| !c.is_null()) {
                        r["coalesce"] = c.clone();
                    }
                }
                host("send", r)
            }
            "store.put" | "store.get" | "store.search" | "store.list" | "store.delete" => host(name, a0.to_wire()),
            // `harness.inspect(targets, {select, since, as})`: a copy of other instances' state.
            "inspect" => {
                let mut r = match args.get(1).map(Value::to_wire) {
                    Some(J::Object(o)) => J::Object(o),
                    None | Some(J::Null) => serde_json::json!({}),
                    _ => return Err("harness.inspect(targets, {select, since, as}): the options are an object".into()),
                };
                r["targets"] = a0.to_wire();
                host("inspect", r)
            }
            "parent" => host(
                "parent",
                serde_json::json!({"name": a0.to_wire(), "args": args.get(1).unwrap_or(&Value::None).to_wire()}),
            ),
            // `harness.wait({ms, events})`: until `ms` passes or one of `events` arrives.
            "wait" if matches!(a0, Value::Map(_)) => host("wait", a0.to_wire()),
            "wait" => return Err("harness.wait expects {ms?, events?}".into()),
            // `harness.machine.call(args)`: this instance's machine; `.get(role).call(args)`: one of several.
            "machine.call" => {
                let role = args.get(1).and_then(Value::as_str).unwrap_or("");
                Request::Call {
                    app: format!("machine:{role}"),
                    args: a0.to_wire(),
                    signal,
                }
            }
            "now" => Request::Now,
            "random" => Request::Random,
            "stop" => Request::Stop { value: a0.to_wire() },
            // `model(opts?)`: the page's own view (the agent lays it out). `model(<View/>, opts?)`
            // below: an ad-hoc view.
            "model" if !matches!(a0, Value::Frag(_)) => {
                let mut opts = if matches!(a0, Value::None | Value::Undef) {
                    args.get(1).map(Value::to_wire).unwrap_or(J::Null)
                } else {
                    a0.to_wire()
                };
                if !matches!(opts, J::Null | J::Object(_)) {
                    return Err(
                        "model(view?, opts?): opts is an object {max_new, sampling, extra_body, tag, priority, retry, pipe, signal}"
                            .into(),
                    );
                }
                if let J::Object(o) = &mut opts {
                    o.remove("signal");
                }
                Request::Call {
                    app: "model".into(),
                    args: if opts.is_null() { serde_json::json!({}) } else { opts },
                    signal,
                }
            }
            // `dispatch(output, {calls?})`: run a model output's calls (all, or those at the
            // indices in `calls`, in that order) on the view it answered.
            "dispatch" => {
                let call = crate::interp::get_attr(&a0, "__call")
                    .map(|v| v.to_wire())
                    .map_err(|_| "dispatch(output): pass the output of model()".to_string())?;
                let mut request = serde_json::json!({"call": call});
                match args.get(1).map(Value::to_wire) {
                    None | Some(serde_json::Value::Null) => {}
                    Some(serde_json::Value::Object(o)) => match o.get("calls") {
                        None | Some(serde_json::Value::Null) => {}
                        Some(serde_json::Value::Array(calls)) if calls.iter().all(serde_json::Value::is_u64) => {
                            request["calls"] = serde_json::Value::Array(calls.clone())
                        }
                        Some(_) => {
                            return Err("dispatch(output, {calls}): calls is a list of call indices (0, 1, ...)".into());
                        }
                    },
                    Some(_) => return Err("dispatch(output, options): options is an object".into()),
                }
                host("dispatch", request)
            }
            // `model(<View/>, opts)`: an ad-hoc prompt, laid out once at the call.
            "model" => {
                let Value::Frag(items) = &a0 else { unreachable!() };
                let enc = self.encoder.ok_or("model(<View/>) needs a bound encoder")?;
                let mut cache = crate::emit::RunCache::new(false);
                let mut live = crate::emit::Live::new(enc, &mut cache);
                live.safe = self.prog.pragmas.iter().any(|p| p == "safe_text");
                // Laid out for the window this call leaves (its own `max_new`, if it gives one).
                let call_max_new = args
                    .get(1)
                    .and_then(|o| crate::interp::get_attr(o, "max_new").ok())
                    .and_then(|v| match v {
                        Value::Int(n) => usize::try_from(n).ok(),
                        Value::Float(n) if n >= 0.0 && n.fract() == 0.0 => Some(n as usize),
                        _ => None,
                    });
                live.window = self.window.map(|w| {
                    crate::emit::Window {
                        max_new: call_max_new.unwrap_or(w.max_new),
                        ..w
                    }
                    .tokens()
                });
                crate::emit::Out::replay(&mut live, items)?;
                let (ids, spans) = live.finish()?;
                if !spans.iter().any(|s| s.label == "protocol" && s.kind == "label") {
                    return Err("model(<View/>): the view renders through no template app (no protocol span)".into());
                }
                // Only what reading the reply needs; the rest of the render stays in the ids.
                let spans = spans
                    .into_iter()
                    .filter(|s| {
                        (s.kind == "label" && matches!(&*s.label, "protocol" | "hosted"))
                            || (s.kind == "affordance" && s.meta.get("handler").is_some())
                            || s.meta.get("img").is_some()
                            || s.kind == "box"
                    })
                    .collect();
                let options = args.get(1).map(Value::to_wire).unwrap_or(J::Null);
                if !matches!(options, J::Null | J::Object(_)) {
                    return Err(
                        "model(<View/>, opts): opts is an object {max_new, sampling, extra_body, tag, priority, retry, pipe, signal}"
                            .into(),
                    );
                }
                Request::Render {
                    ids,
                    spans,
                    options: with_signal(options),
                }
            }
            _ => return Err(format!("unknown harness method {name}")),
        };
        if let Some((clock, rng)) = self.services.as_mut() {
            if name == "now" {
                return Ok(Value::Int(*clock));
            }
            if name == "random" {
                *rng ^= *rng << 13;
                *rng ^= *rng >> 7;
                *rng ^= *rng << 17;
                return Ok(Value::Float((*rng >> 11) as f64 / (1u64 << 53) as f64));
            }
        }
        let i = self
            .effects
            .as_mut()
            .ok_or("harness effects require an execution context")?
            .register(request)?;
        let realm = self.realm();
        let promise = realm.borrow_mut().external(self.task, i);
        if matches!(name, "now" | "random") {
            let slot = &self.effects.as_ref().unwrap().slots[i];
            if let Some(outcome) = &slot.outcome {
                realm.borrow_mut().reply(self.task, i, &slot.request, outcome);
            }
            self.resolve_promise(&Value::Promise(promise))
        } else {
            Ok(Value::Promise(promise))
        }
    }
}

/// A model output (`model()`'s result) as a value: its `ids` and `screen.ids` are token runs.
pub(crate) fn model_output_value(v: &J) -> Value {
    let tokens = |ids: &J| -> Option<Value> {
        let ids: Vec<u32> = ids
            .as_array()?
            .iter()
            .map(|x| x.as_u64().map(|t| t as u32))
            .collect::<Option<_>>()?;
        Some(Value::tokens(ids.into(), Rc::from(Vec::new())))
    };
    let out = Value::from_json(v);
    if let Value::Map(m) = &out {
        let mut m = m.write().expect("a fresh object");
        if let Some(t) = tokens(&v["ids"]) {
            m.insert(Rc::from("ids"), t);
        }
        if let (Some(t), Some(Value::Map(s))) = (tokens(&v["screen"]["ids"]), m.get("screen")) {
            s.write().expect("a fresh object").insert(Rc::from("ids"), t);
        }
    }
    out
}

/// The name of a typed error (`AbortError: ...`, `TimeoutError: ...`), if `e` is one.
pub fn typed_error(e: &str) -> Option<&'static str> {
    [
        "TypeError",
        "ReferenceError",
        "RangeError",
        "SyntaxError",
        "URIError",
        "EvalError",
        "DataCloneError",
        "AbortError",
        "TimeoutError",
        "InvalidStateError",
        "AggregateError",
        "ContextError",
        "ModelError",
    ]
    .into_iter()
    .find(|n| e.starts_with(n) && e[n.len()..].starts_with(": "))
}
