//! Rendering chat requests for a model server, in place of a Jinja chat template and a tokenizer
//! pass: a conversation goes in as the server has it (messages, tools, the template's keyword
//! arguments) and its prompt comes out as token ids, through a template view (`views/`), which
//! produces the ids the model's official template and tokenizer would.
//!
//! A server sees the same conversation again and again, a turn longer each time. A
//! [`ChatRenderer`] keeps what it rendered: a request that starts with the messages of an earlier
//! one costs what is new. It owns its rendering threads (a view's values are not shared between
//! threads); a conversation always goes to the same thread, which keeps the conversations it
//! rendered most recently. The tokenizer is loaded once and shared.
//!
//! ```no_run
//! # extern crate affordance_vm as affordance;
//! use affordance::chat_render::{ChatRenderer, Options};
//! use serde_json::json;
//! let renderer = ChatRenderer::json(Options::new("views/qwen/qwen35.tsx", "Qwen36", "tokenizer.json")).unwrap();
//! let messages = vec![json!({"role": "user", "content": "hello"})];
//! let ids = renderer.render(&messages, None, &json!({"add_generation_prompt": true})).unwrap();
//! ```
//!
//! The message type is the caller's: a server passes its own message values with a function
//! that turns one into the JSON a chat template reads, and that function runs only for messages
//! the renderer has not seen at their place before (they are compared with `==`).
use crate::emit::{Encoder, RunCache};
use crate::value::{Map, Value};
use crate::{View, state_from_json};
use serde_json::{Value as J, json};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, mpsc};

/// What a [`ChatRenderer`] is made from.
#[derive(Debug, Clone)]
pub struct Options {
    /// The template view: a `.tsx` file.
    pub view: PathBuf,
    /// The view's component (`views/index.json` lists each model's).
    pub entry: String,
    /// The model's `tokenizer.json`.
    pub tokenizer: PathBuf,
    /// The tokenizer's special tokens as the template names them: `{"bos_token": "...", ...}`.
    pub special: J,
    /// Rendering threads. A conversation is always rendered by the same one.
    pub workers: usize,
    /// How many conversations each thread keeps the renders of (the least recently used goes).
    pub kept_conversations: usize,
    /// Token ids a thread may hold in kept conversations before the least recently used go
    /// (counted as the length of each conversation's last prompt).
    pub kept_tokens: usize,
}

impl Options {
    /// Options for a view, with defaults: up to 8 threads, 32 conversations and 4 million
    /// prompt tokens kept a thread, no special tokens.
    pub fn new(view: impl Into<PathBuf>, entry: impl Into<String>, tokenizer: impl Into<PathBuf>) -> Self {
        Options {
            view: view.into(),
            entry: entry.into(),
            tokenizer: tokenizer.into(),
            special: json!({}),
            workers: std::thread::available_parallelism().map_or(4, |n| n.get().min(8)),
            kept_conversations: 32,
            kept_tokens: 4_000_000,
        }
    }
}

/// Why a request was not rendered.
#[derive(Debug, Clone, PartialEq)]
pub enum RenderError {
    /// The template raised: the request is one the model's official template rejects too (a
    /// tool message with no call before it, an unknown role). The text is the template's.
    Raised(String),
    /// Anything else: a message that could not be converted, a view that failed to run.
    Failed(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RenderError::Raised(message) | RenderError::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for RenderError {}

/// Turns one of the caller's messages into the JSON a chat template reads
/// (`{"role": ..., "content": ..., ...}`).
pub type Convert<M> = fn(&M) -> Result<J, String>;

struct Job<M> {
    key: u64,
    messages: Vec<M>,
    /// Everything but the messages: `{"tools": ..., "kwargs": {...}}`.
    rest: J,
    reply: mpsc::Sender<Result<Vec<u32>, RenderError>>,
}

/// One conversation as a thread remembers it: the messages of its last request, each with the
/// value the view was given for it, and what the view memoized.
struct Conversation<M> {
    key: u64,
    used: u64,
    tokens: usize,
    cache: RunCache,
    kept: Vec<(M, Value)>,
    /// The tool list of its last request, with the value the view was given for it: the same
    /// list is given as the same value, since a view's kept turns depend on the tools they were
    /// rendered with.
    tools: Option<(String, Value)>,
}

/// Going on from the last message instead of starting a new one. A server's template code cuts the
/// prompt after that message; here only a view that reads the argument does.
const CONTINUE: &str = "continue_final_message";

struct Worker<M> {
    enc: Arc<Encoder>,
    view: View,
    /// Whether the view reads `continue_final_message`.
    continues: bool,
    special: J,
    convert: Convert<M>,
    /// Whether a kept message is the request's message: what the view reads of it is the same.
    same: fn(&M, &M) -> bool,
    conversations: Vec<Conversation<M>>,
    clock: u64,
    kept_conversations: usize,
    kept_tokens: usize,
}

/// Whether the view's code names `continue_final_message` anywhere (its syntax tree, as text).
fn reads_continue(view: &View) -> bool {
    format!("{:?}{:?}", view.prog.funcs, view.prog.consts).contains(CONTINUE)
}

impl<M: PartialEq> Worker<M> {
    fn render(&mut self, key: u64, messages: Vec<M>, rest: &J) -> Result<Vec<u32>, RenderError> {
        // A view that ignored it would end the message it was asked to go on with.
        if !self.continues && !matches!(rest["kwargs"][CONTINUE], J::Null | J::Bool(false)) {
            return Err(RenderError::Failed(format!(
                "{CONTINUE} is not supported by this model's template view: leave it out, or send the text to go on from as the prompt"
            )));
        }
        self.clock += 1;
        let at = match self.conversations.iter().position(|c| c.key == key) {
            Some(at) => at,
            None => {
                self.conversations.push(Conversation {
                    key,
                    used: 0,
                    tokens: 0,
                    cache: RunCache::new(true),
                    kept: Vec::new(),
                    tools: None,
                });
                self.conversations.len() - 1
            }
        };
        let conversation = &mut self.conversations[at];
        conversation.used = self.clock;
        let mut values = Vec::with_capacity(messages.len());
        for (i, message) in messages.into_iter().enumerate() {
            if conversation
                .kept
                .get(i)
                .is_some_and(|(kept, _)| (self.same)(kept, &message))
            {
                values.push(conversation.kept[i].1.clone());
                continue;
            }
            let converted = match (self.convert)(&message) {
                Ok(v) => v,
                Err(error) => {
                    // A conversation whose first render fails during conversion must not remain in
                    // the cache: distinct failing keys would otherwise grow `conversations`
                    // without bound and bypass eviction.
                    if conversation.tokens == 0 {
                        self.conversations.remove(at);
                    }
                    return Err(RenderError::Failed(error));
                }
            };
            let value = Value::from_json(&converted);
            conversation.kept.truncate(i);
            conversation.kept.push((message, value.clone()));
            values.push(value);
        }
        conversation.kept.truncate(values.len());
        let mut state: Map = (*state_from_json(rest, &self.special)).clone();
        state.insert(Rc::from("messages"), Value::list(values));
        if !rest["tools"].is_null() {
            // The same table byte for byte, key order included (JSON maps compare without it).
            let text = rest["tools"].to_string();
            match &conversation.tools {
                Some((kept, value)) if *kept == text => {
                    state.insert(Rc::from("tools"), value.clone());
                }
                _ => {
                    if let Some(value) = state.get("tools") {
                        conversation.tools = Some((text, value.clone()));
                    }
                }
            }
        }
        conversation.cache.next_generation();
        let now = chrono::Utc::now().naive_utc();
        let rendered = match self
            .view
            .render(&self.enc, Rc::new(state), &mut conversation.cache, now)
        {
            Ok(rendered) => rendered,
            Err(error) => {
                // A conversation whose first render fails is not kept: requests that only ever
                // fail must not fill the cache with entries nothing evicts.
                if conversation.tokens == 0 {
                    self.conversations.remove(at);
                }
                return Err(match error.strip_prefix("raise: ") {
                    Some(message) => RenderError::Raised(message.to_owned()),
                    None => RenderError::Failed(error),
                });
            }
        };
        conversation.tokens = rendered.ids.len();
        // Keep within the bounds: the least recently used conversations go (never this one).
        while self.conversations.len() > 1
            && (self.conversations.len() > self.kept_conversations
                || self.conversations.iter().map(|c| c.tokens).sum::<usize>() > self.kept_tokens)
        {
            let oldest = (0..self.conversations.len())
                .min_by_key(|&i| self.conversations[i].used)
                .expect("not empty");
            self.conversations.swap_remove(oldest);
        }
        Ok(rendered.ids)
    }
}

/// Two JSON values with the same keys in the same order and the same values: equal as a
/// template prints them.
fn same_json(a: &J, b: &J) -> bool {
    match (a, b) {
        (J::Object(a), J::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|((ka, va), (kb, vb))| ka == kb && same_json(va, vb))
        }
        (J::Array(a), J::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_json(a, b)),
        // As printed: 0.0 and -0.0 are equal numbers and different text.
        (J::Number(a), J::Number(b)) => a.to_string() == b.to_string(),
        _ => a == b,
    }
}

/// Renders chat requests to token ids with a template view. See the module's description.
pub struct ChatRenderer<M = J> {
    workers: Vec<mpsc::Sender<Job<M>>>,
}

impl ChatRenderer<J> {
    /// A renderer whose messages are already the JSON a chat template reads.
    pub fn json(options: Options) -> Result<Self, String> {
        // A template reads a message's maps in order (a tool call's arguments are printed so),
        // and JSON values compare without it.
        Self::with(options, |message| Ok(message.clone()), same_json)
    }
}

impl<M: PartialEq + Clone + std::fmt::Debug + Send + 'static> ChatRenderer<M> {
    /// A renderer for the caller's message type. The tokenizer is loaded once; each rendering
    /// thread loads the view. A view or tokenizer that does not load is an error here, not at the
    /// first request.
    pub fn new(options: Options, convert: Convert<M>) -> Result<Self, String> {
        Self::with(options, convert, |a, b| a == b)
    }

    fn with(options: Options, convert: Convert<M>, same: fn(&M, &M) -> bool) -> Result<Self, String> {
        let enc = Arc::new(Encoder::from_file(&options.tokenizer.to_string_lossy())?);
        let mut workers = Vec::new();
        let mut loading = Vec::new();
        for _ in 0..options.workers.max(1) {
            let (jobs, inbox) = mpsc::channel::<Job<M>>();
            let (loaded, load) = mpsc::channel::<Result<(), String>>();
            let (enc, options) = (enc.clone(), options.clone());
            std::thread::Builder::new()
                .name("affordance-render".into())
                .spawn(move || {
                    let view = match View::load(&options.view, &options.entry, &enc) {
                        Ok(view) => view,
                        Err(error) => {
                            let _ = loaded.send(Err(error));
                            return;
                        }
                    };
                    let _ = loaded.send(Ok(()));
                    let mut worker = Worker {
                        enc,
                        continues: reads_continue(&view),
                        view,
                        special: options.special,
                        convert,
                        same,
                        conversations: Vec::new(),
                        clock: 0,
                        kept_conversations: options.kept_conversations.max(1),
                        kept_tokens: options.kept_tokens,
                    };
                    while let Ok(job) = inbox.recv() {
                        let _ = job.reply.send(worker.render(job.key, job.messages, &job.rest));
                    }
                })
                .map_err(|e| format!("chat renderer: {e}"))?;
            workers.push(jobs);
            loading.push(load);
        }
        for load in loading {
            load.recv()
                .map_err(|_| "chat renderer: a rendering thread died".to_string())??;
        }
        Ok(ChatRenderer { workers })
    }

    /// The prompt of a request, as token ids. `tools` is the request's tool list as the template
    /// reads it (or none); `kwargs` the template's keyword arguments, with
    /// `add_generation_prompt` among them. `continue_final_message` is an error for a view that
    /// does not read it. Blocks while a rendering thread renders it.
    pub fn render(&self, messages: &[M], tools: Option<&J>, kwargs: &J) -> Result<Vec<u32>, RenderError> {
        // A conversation's key: its first two messages (a system prompt alone is shared by many).
        // Two conversations with the same key share a slot, which costs time, never correctness:
        // a request is only given the values of messages equal to its own.
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for message in messages.iter().take(2) {
            format!("{message:?}").hash(&mut hasher);
        }
        let key = hasher.finish();
        let (reply, answer) = mpsc::channel();
        let job = Job {
            key,
            messages: messages.to_vec(),
            rest: json!({"messages": [], "tools": tools, "kwargs": kwargs}),
            reply,
        };
        let died = || RenderError::Failed("chat renderer: a rendering thread died".into());
        self.workers[(key % self.workers.len() as u64) as usize]
            .send(job)
            .map_err(|_| died())?;
        answer.recv().map_err(|_| died())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_conversion_evicts_new_conversation_entry() {
        let enc = Arc::new(Encoder::from_file(affordance_test_support::tokenizer().to_str().unwrap()).unwrap());
        let dir = std::env::temp_dir().join(format!("aff-chat-render-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let view_path = dir.join("app.tsx");
        std::fs::write(
            &view_path,
            "export default function Main({ messages }) { return String(messages.length); }",
        )
        .unwrap();
        let view = View::load(&view_path, "Main", &enc).unwrap();
        let mut worker: Worker<String> = Worker {
            enc,
            continues: reads_continue(&view),
            view,
            special: json!({}),
            convert: |_| Err("bad message".into()),
            same: |a, b| a == b,
            conversations: Vec::new(),
            clock: 0,
            kept_conversations: 4,
            kept_tokens: 1024,
        };
        let rest = json!({"messages": [], "tools": null, "kwargs": {}});
        for key in 0..20u64 {
            assert!(matches!(
                worker.render(key, vec![format!("m{key}")], &rest),
                Err(RenderError::Failed(_))
            ));
        }
        assert!(
            worker.conversations.is_empty(),
            "failed conversions must not retain cache entries, got {}",
            worker.conversations.len()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
