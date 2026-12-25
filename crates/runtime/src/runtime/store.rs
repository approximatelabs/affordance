//! Blob storage, per agent (the browser's IndexedDB): large payloads the app keeps out of the
//! prompt and reads back on demand (`read_event`, `search_history`). Optionally persisted as an
//! append-only JSONL file per agent; then the store keeps only where each text is in that file
//! and reads it back when asked, so a long run's payloads are not held in memory.
//!
//! - `store.put {text, key?}` -> `{key}` (keys default to `b1`, `b2`, ...)
//! - `store.get {key, offset?, limit?}` -> `{key, text, offset, total}` (offsets in characters)
//! - `store.delete {key}` -> `{key, deleted}`
//! - `store.search {query, limit?}` -> `{hits: [{key, at, snippet}], total}` (case-insensitive)
//! - `store.list {}` -> `{keys}`
use super::blobs::Blobs;
use serde_json::{Value as J, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Filename for an instance's store log at compaction generation `generation`.
pub(crate) fn store_filename(generation: u64) -> String {
    if generation == 0 {
        "store.jsonl".to_owned()
    } else {
        format!("store.{generation}.jsonl")
    }
}

#[derive(serde::Deserialize)]
struct Record {
    #[serde(default)]
    key: String,
    /// The request that wrote it (`call_for`), so the same request after a restore gets this key.
    #[serde(default)]
    req: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    deleted: bool,
    /// For delete records: whether the key existed when deleted (defaults to `true` for older records).
    #[serde(default)]
    existed: Option<bool>,
    /// Counter-only or receipt-only sentinel written during compaction without mutating live keys.
    #[serde(default)]
    counter_only: bool,
    /// Optional stored reply for a preserved pending request receipt across compaction.
    #[serde(default)]
    receipt: Option<J>,
    next: u64,
}

/// Where a text is: in memory (no store file), or the byte range of its line in the store file
/// alongside any blob hashes referenced by that text (for fast online GC root collection).
enum At {
    Heap(String),
    Line(u64, usize, Vec<String>),
}

/// Prepared store compaction waiting on `commit.jsonl` rotation before switching generations.
pub(crate) struct SpaceCompaction {
    new_gen: u64,
    file: Option<(PathBuf, u64)>,
    blobs: BTreeMap<String, At>,
    retained_reqs: std::collections::HashMap<String, J>,
}

impl SpaceCompaction {
    pub(crate) fn file(&self) -> Option<(&std::path::Path, u64)> {
        self.file.as_ref().map(|(p, len)| (p.as_path(), *len))
    }
}

#[derive(Default)]
struct Space {
    blobs: BTreeMap<String, At>,
    order: Vec<String>,
    next: u64,
    generation: u64,
    ephemeral: bool,
    write_error: Option<String>,
    /// The answer each request wrote: a request made again (a restore issues a put or delete whose
    /// result was not committed) is answered with it, not applied twice.
    requests: std::collections::HashMap<String, J>,
    /// The descriptor deferred puts write through, and the file it is open on: every put of the
    /// space appends through it, and the commit syncs through a copy of it (`writer`), so a write
    /// error the kernel reports once reaches the commit whichever put's line it was.
    writer: Option<(PathBuf, Arc<std::fs::File>)>,
}

fn text_blob_hashes(text: &str) -> Vec<String> {
    super::blobs::ref_hash(text).into_iter().map(str::to_owned).collect()
}

/// Blob texts are kept as given: a large one arrives as a blob reference (`blobs.rs`) and stays
/// one, so the store holds keys and references, and reads slices from the mapped blob.
#[derive(Default)]
pub struct Store {
    spaces: Mutex<BTreeMap<String, Arc<Mutex<Space>>>>,
    /// Where each instance's store file lives (in its own directory), with a run directory.
    layout: Option<Arc<super::layout::Layout>>,
    blobs: Option<Arc<Blobs>>,
    /// A put's record is synced by the runtime's journal commit, not by the put.
    deferred: bool,
}

impl Store {
    /// A store in the run directory `dir` (each instance's file in its own directory), or in
    /// memory without one.
    pub fn new(dir: Option<PathBuf>) -> Store {
        Store::with_blobs(dir, None)
    }
    /// A store whose large texts go to `blobs`.
    pub fn with_blobs(dir: Option<PathBuf>, blobs: Option<Arc<Blobs>>) -> Store {
        Store {
            spaces: Mutex::new(BTreeMap::new()),
            layout: dir.map(|d| Arc::new(super::layout::Layout::open(&d))),
            blobs,
            deferred: false,
        }
    }
    /// The run directory's layout this store uses (the runtime uses the same one).
    pub(crate) fn layout(&self) -> Option<Arc<super::layout::Layout>> {
        self.layout.clone()
    }
    /// Leave syncing a put's record to the caller (the runtime commits it with the journals,
    /// using `file_len`).
    pub fn deferring(mut self) -> Store {
        self.deferred = true;
        self
    }
    /// The store file of `agent`, and its length (0 when absent).
    /// A descriptor that wrote `agent`'s store file in a deferred put, for the commit's sync.
    pub fn writer(&self, agent: &str) -> Option<Arc<std::fs::File>> {
        let space = self.spaces.lock().unwrap().get(agent).cloned()?;
        let space = space.lock().unwrap();
        space.writer.as_ref().map(|(_, f)| f.clone())
    }
    pub fn file_len(&self, agent: &str) -> Option<(PathBuf, u64)> {
        self.file_len_gen(agent).map(|(path, _, len)| (path, len))
    }
    /// The store file of `agent`, its current generation, and its byte length (none for ephemeral).
    pub(crate) fn file_len_gen(&self, agent: &str) -> Option<(PathBuf, u64, u64)> {
        let (ephemeral, generation) = self
            .spaces
            .lock()
            .unwrap()
            .get(agent)
            .map(|s| {
                let s = s.lock().unwrap();
                (s.ephemeral, s.generation)
            })
            .unwrap_or((false, 0));
        if ephemeral {
            return None;
        }
        self.file_for(agent, generation).map(|path| {
            let len = std::fs::metadata(&path).map_or(0, |m| m.len());
            (path, generation, len)
        })
    }
    /// Mark `agent`'s store space as in-memory only (ephemeral persistence: zero disk writes).
    pub(crate) fn mark_ephemeral(&self, agent: &str) {
        let handle = self.space(agent);
        let mut space = handle.lock().unwrap();
        space.ephemeral = true;
        space.writer = None;
    }
    /// Collect blob hashes referenced by all live entries across durable store spaces.
    pub(crate) fn live_blob_refs(&self, out: &mut BTreeSet<String>) {
        let handles: Vec<Arc<Mutex<Space>>> = self.spaces.lock().unwrap().values().cloned().collect();
        for handle in handles {
            let space = handle.lock().unwrap();
            if space.ephemeral {
                continue;
            }
            for at in space.blobs.values() {
                match at {
                    At::Line(_, _, hashes) => out.extend(hashes.iter().cloned()),
                    At::Heap(s) => {
                        if let Some(h) = super::blobs::ref_hash(s) {
                            out.insert(h.to_owned());
                        }
                    }
                }
            }
        }
    }
    /// Write only the live keys of `agent` (plus any `pending_reqs` receipts for in-flight store
    /// calls) to `store.<new_gen>.jsonl` and sync it, without yet switching the live space until
    /// `commit.jsonl` promotes `new_gen` (`finish_compact`).
    pub(crate) fn compact_to(
        &self,
        agent: &str,
        new_gen: u64,
        pending_reqs: &std::collections::HashSet<String>,
    ) -> Result<Option<SpaceCompaction>, String> {
        let Some(layout) = &self.layout else {
            return Ok(None);
        };
        let handle = self.space(agent);
        let space = handle.lock().unwrap();
        if space.ephemeral {
            return Ok(None);
        }
        let Some(dir) = layout.dir(agent) else {
            return Ok(None);
        };
        let old_path = dir.join(store_filename(space.generation));
        let mut retained_reqs: std::collections::HashMap<String, J> = std::collections::HashMap::new();
        for req in pending_reqs {
            if let Some(reply) = space.requests.get(req) {
                retained_reqs.insert(req.clone(), reply.clone());
            }
        }
        if !old_path.exists() && space.blobs.is_empty() && space.next == 0 && retained_reqs.is_empty() {
            return Ok(Some(SpaceCompaction {
                new_gen,
                file: None,
                blobs: BTreeMap::new(),
                retained_reqs,
            }));
        }
        let old_file = if old_path.exists() {
            Some(std::fs::File::open(&old_path).map_err(|e| format!("{}: {e}", old_path.display()))?)
        } else {
            None
        };
        let new_path = dir.join(store_filename(new_gen));
        let mut new_file = std::fs::File::create(&new_path).map_err(|e| format!("{}: {e}", new_path.display()))?;
        let mut new_blobs = BTreeMap::new();
        let mut written_reqs = std::collections::HashSet::new();
        let mut offset = 0u64;
        for key in &space.order {
            let at = &space.blobs[key];
            let (text, req) = Store::read_record(old_file.as_ref(), at)?;
            let mut record = json!({"key": key, "text": text, "next": space.next});
            if let Some(req) = req {
                written_reqs.insert(req.clone());
                if let Some(reply) = space.requests.get(&req) {
                    retained_reqs.insert(req.clone(), reply.clone());
                }
                record["req"] = json!(req);
            }
            let mut line = record.to_string();
            line.push('\n');
            new_file
                .write_all(line.as_bytes())
                .map_err(|e| format!("{}: {e}", new_path.display()))?;
            let hashes = text_blob_hashes(&text);
            new_blobs.insert(key.clone(), At::Line(offset, line.len() - 1, hashes));
            offset += line.len() as u64;
        }
        // Preserve any pending store request receipt whose key was deleted or overwritten so a
        // crash retry after compaction still replays its exact answer.
        for (req, reply) in &retained_reqs {
            if written_reqs.contains(req) {
                continue;
            }
            let mut line = json!({
                "counter_only": true,
                "req": req,
                "receipt": reply,
                "next": space.next,
            })
            .to_string();
            line.push('\n');
            new_file
                .write_all(line.as_bytes())
                .map_err(|e| format!("{}: {e}", new_path.display()))?;
            offset += line.len() as u64;
        }
        if offset == 0 && space.next > 0 {
            let mut line = json!({"counter_only": true, "next": space.next}).to_string();
            line.push('\n');
            new_file
                .write_all(line.as_bytes())
                .map_err(|e| format!("{}: {e}", new_path.display()))?;
            offset += line.len() as u64;
        }
        new_file
            .sync_all()
            .map_err(|e| format!("{}: {e}", new_path.display()))?;
        Ok(Some(SpaceCompaction {
            new_gen,
            file: Some((new_path, offset)),
            blobs: new_blobs,
            retained_reqs,
        }))
    }
    /// Switch `agent` to the compacted generation after `commit.jsonl` has promoted it.
    pub(crate) fn finish_compact(&self, agent: &str, comp: SpaceCompaction) {
        let handle = self.space(agent);
        let mut space = handle.lock().unwrap();
        space.generation = comp.new_gen;
        if comp.file.is_some() {
            space.blobs = comp.blobs;
            space.writer = None;
        }
        space.requests = comp.retained_reqs;
    }
    /// The blob store its large texts go to, if any.
    pub fn blobs(&self) -> Option<&Arc<Blobs>> {
        self.blobs.as_ref()
    }

    fn space(&self, agent: &str) -> Arc<Mutex<Space>> {
        self.spaces.lock().unwrap().entry(agent.into()).or_default().clone()
    }

    /// A new mount is a new store, including any descendants of its old incarnation.
    /// The host serializes subtree retirement and calls on their owning worker.
    pub(crate) fn forget_tree(&self, agent: &str) {
        let prefix = format!("{agent}/");
        self.spaces
            .lock()
            .unwrap()
            .retain(|id, _| id != agent && !id.starts_with(&prefix));
    }

    fn with_text<R>(&self, s: &str, f: impl FnOnce(&str) -> R) -> Result<R, String> {
        match &self.blobs {
            Some(b) => b.with_text(s, f),
            None => Ok(f(s)),
        }
    }

    /// The agent's store file, open for reading (none without a store directory or for ephemeral).
    fn open(&self, agent: &str, space: &Space) -> Result<Option<std::fs::File>, String> {
        if space.ephemeral {
            return Ok(None);
        }
        let Some(path) = self.file_for(agent, space.generation).filter(|p| p.exists()) else {
            return Ok(None);
        };
        std::fs::File::open(&path)
            .map(Some)
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The text of `at`, read from the store file `f` when it lives there.
    fn read(f: Option<&std::fs::File>, at: &At) -> Result<String, String> {
        Ok(Self::read_record(f, at)?.0)
    }

    fn read_record(f: Option<&std::fs::File>, at: &At) -> Result<(String, Option<String>), String> {
        match at {
            At::Heap(s) => Ok((s.clone(), None)),
            At::Line(offset, len, _) => {
                use std::os::unix::fs::FileExt;
                let f = f.ok_or("the store file is missing")?;
                let mut buf = vec![0; *len];
                f.read_exact_at(&mut buf, *offset).map_err(|e| format!("store: {e}"))?;
                let record: Record = serde_json::from_slice(&buf).map_err(|e| format!("store: invalid record: {e}"))?;
                let text = record.text.ok_or_else(|| "store: record is missing text".to_string())?;
                Ok((text, record.req))
            }
        }
    }

    fn file_for(&self, agent: &str, generation: u64) -> Option<PathBuf> {
        self.layout
            .as_ref()?
            .dir(agent)
            .map(|d| d.join(store_filename(generation)))
    }

    /// Load an agent's persisted blobs at generation 0 (on restore).
    pub fn load(&self, agent: &str) -> Result<(), String> {
        self.load_gen(agent, 0, 0)
    }

    /// Load an agent's persisted blobs at generation `generation` (on restore). The first
    /// `committed` bytes of the file are refused if they are damaged, and never repaired.
    pub fn load_gen(&self, agent: &str, generation: u64, committed: u64) -> Result<(), String> {
        let handle = self.space(agent);
        let mut current = handle.lock().unwrap();
        let mut space = Space {
            generation,
            ..Space::default()
        };
        if let Some(path) = self.file_for(agent, generation)
            && let Some(reader) = super::jsonl::JsonLines::<Record>::open(&path, "store", committed)?
        {
            for row in reader {
                let row = row?;
                let record = row.value;
                if record.next < space.next {
                    return Err(format!(
                        "{} at byte {}: store counter moved backwards",
                        path.display(),
                        row.offset
                    ));
                }
                if record.counter_only {
                    if let (Some(req), Some(receipt)) = (record.req, record.receipt) {
                        space.requests.insert(req, receipt);
                    }
                } else if record.deleted {
                    let existed = record.existed.unwrap_or(true);
                    if existed {
                        space.blobs.remove(&record.key);
                        space.order.retain(|k| k != &record.key);
                    }
                    if let Some(req) = record.req {
                        space
                            .requests
                            .insert(req, json!({"key": record.key, "deleted": existed}));
                    }
                } else {
                    let Some(text) = record.text else {
                        return Err(format!(
                            "{} at byte {}: store record is missing text",
                            path.display(),
                            row.offset
                        ));
                    };
                    if !space.blobs.contains_key(&record.key) {
                        space.order.push(record.key.clone());
                    }
                    if let Some(req) = record.req {
                        space.requests.insert(req, json!({"key": record.key}));
                    }
                    let hashes = text_blob_hashes(&text);
                    space.blobs.insert(record.key, At::Line(row.offset, row.len, hashes));
                }
                space.next = record.next;
            }
        }
        *current = space;
        Ok(())
    }

    /// Serve one `harness.store.*` call (`put`, `get`, `search`, `list`) for `agent`.
    pub fn call(&self, agent: &str, op: &str, args: &J) -> Result<J, String> {
        self.call_for(agent, op, args, None)
    }

    /// Serve a call made by `request` (an id that stays the same when the call is made again,
    /// as the runtime's instance incarnation and task are on restore). A put whose request
    /// already wrote a record returns that record's key and writes nothing: the same put after a
    /// crash, its record committed and its result not, does not make a second entry.
    pub fn call_for(&self, agent: &str, op: &str, args: &J, request: Option<&str>) -> Result<J, String> {
        let handle = self.space(agent);
        let mut space = handle.lock().unwrap();
        match op {
            "store.put" => {
                if let Some(error) = &space.write_error {
                    return Err(format!("store writes disabled until reload: {error}"));
                }
                if let Some(reply) = request.and_then(|r| space.requests.get(r)) {
                    return Ok(reply.clone());
                }
                let text = args["text"].as_str().ok_or("store.put needs text")?.to_string();
                let mut next = space.next;
                let key = match args["key"].as_str() {
                    Some(k) => k.to_string(),
                    None => loop {
                        next = next.checked_add(1).ok_or("store key counter exhausted")?;
                        let key = format!("b{next}");
                        if !space.blobs.contains_key(&key) {
                            break key;
                        }
                    },
                };
                let file = if space.ephemeral {
                    None
                } else {
                    match &self.layout {
                        Some(layout) => Some(layout.dir_or_new(agent)?.join(store_filename(space.generation))),
                        None => None,
                    }
                };
                let at = match file {
                    Some(path) => {
                        let hashes = text_blob_hashes(&text);
                        let f = match space.writer.take() {
                            Some((open, f)) if open == path => f,
                            _ => Arc::new(
                                std::fs::OpenOptions::new()
                                    .create(true)
                                    .append(true)
                                    .open(&path)
                                    .map_err(|e| e.to_string())?,
                            ),
                        };
                        let mut record = json!({"key": key, "text": text, "next": next});
                        if let Some(req) = request {
                            record["req"] = json!(req);
                        }
                        let mut line = record.to_string();
                        line.push('\n');
                        let deferred = self.deferred;
                        let offset = append_or_rollback(&f, deferred, |mut f| {
                            f.write_all(line.as_bytes())?;
                            if deferred {
                                return Ok(());
                            }
                            f.sync_all()?;
                            std::fs::File::open(path.parent().unwrap())?.sync_all()
                        })
                        .map_err(|failure| {
                            let error = format!("{}: {}", path.display(), failure.message);
                            if failure.unknown_tail {
                                space.write_error = Some(error.clone());
                            }
                            error
                        });
                        // Kept after a failed put too: it wrote the space's earlier lines.
                        if deferred {
                            space.writer = Some((path.clone(), f));
                        }
                        let offset = offset?;
                        At::Line(offset, line.len() - 1, hashes)
                    }
                    None => At::Heap(text),
                };
                if !space.blobs.contains_key(&key) {
                    space.order.push(key.clone());
                }
                space.blobs.insert(key.clone(), at);
                space.next = next;
                let reply = json!({"key": key});
                if let Some(req) = request {
                    space.requests.insert(req.to_string(), reply.clone());
                }
                Ok(reply)
            }
            "store.delete" => {
                if let Some(error) = &space.write_error {
                    return Err(format!("store writes disabled until reload: {error}"));
                }
                if let Some(reply) = request.and_then(|r| space.requests.get(r)) {
                    return Ok(reply.clone());
                }
                let key = args["key"].as_str().ok_or("store.delete needs key")?.to_string();
                let existed = space.blobs.contains_key(&key);
                let file = if space.ephemeral {
                    None
                } else {
                    match &self.layout {
                        Some(layout) => Some(layout.dir_or_new(agent)?.join(store_filename(space.generation))),
                        None => None,
                    }
                };
                if let Some(path) = file {
                    let f = match space.writer.take() {
                        Some((open, f)) if open == path => f,
                        _ => Arc::new(
                            std::fs::OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(&path)
                                .map_err(|e| e.to_string())?,
                        ),
                    };
                    let mut record = json!({"key": key, "deleted": true, "existed": existed, "next": space.next});
                    if let Some(req) = request {
                        record["req"] = json!(req);
                    }
                    let mut line = record.to_string();
                    line.push('\n');
                    let deferred = self.deferred;
                    let res = append_or_rollback(&f, deferred, |mut f| {
                        f.write_all(line.as_bytes())?;
                        if deferred {
                            return Ok(());
                        }
                        f.sync_all()?;
                        std::fs::File::open(path.parent().unwrap())?.sync_all()
                    })
                    .map_err(|failure| {
                        let error = format!("{}: {}", path.display(), failure.message);
                        if failure.unknown_tail {
                            space.write_error = Some(error.clone());
                        }
                        error
                    });
                    if deferred {
                        space.writer = Some((path.clone(), f));
                    }
                    res?;
                }
                if existed {
                    space.blobs.remove(&key);
                    space.order.retain(|k| k != &key);
                }
                let reply = json!({"key": key, "deleted": existed});
                if let Some(req) = request {
                    space.requests.insert(req.to_string(), reply.clone());
                }
                Ok(reply)
            }
            "store.get" => {
                let key = args["key"].as_str().ok_or("store.get needs key")?;
                let Some(at) = space.blobs.get(key) else {
                    return Ok(json!({"key": key, "missing": true}));
                };
                let text = &Store::read(self.open(agent, &space)?.as_ref(), at)?;
                let (offset, limit) = (
                    args["offset"].as_u64().unwrap_or(0) as usize,
                    args["limit"].as_u64().map(|l| l as usize),
                );
                self.with_text(text, |text| {
                    let total = text.chars().count();
                    let offset = offset.min(total);
                    let end = limit.map(|l| offset.saturating_add(l).min(total)).unwrap_or(total);
                    json!({"key": key, "text": char_range(text, offset, end), "offset": offset, "total": total})
                })
            }
            "store.search" => {
                let q = args["query"].as_str().ok_or("store.search needs query")?.to_lowercase();
                let limit = args["limit"].as_u64().unwrap_or(5) as usize;
                let mut hits = vec![];
                let f = self.open(agent, &space)?;
                for key in &space.order {
                    let text = Store::read(f.as_ref(), &space.blobs[key])?;
                    let hit = self.with_text(&text, |text| {
                        let at = find_ci(text, &q)?;
                        let start = at.saturating_sub(80);
                        Some(json!({"key": key, "at": at, "snippet": char_range(text, start, at + q.chars().count() + 80)}))
                    })?;
                    hits.extend(hit);
                }
                let total = hits.len();
                hits.truncate(limit);
                Ok(json!({"hits": hits, "total": total}))
            }
            "store.list" => Ok(json!({"keys": space.order})),
            other => Err(format!("unknown store operation {other}")),
        }
    }
}

struct AppendFailure {
    message: String,
    unknown_tail: bool,
}

/// Failure leaves the previous durable prefix intact, or explicitly makes further appends unsafe.
/// `deferred`: the commit syncs the file. A rollback then only truncates: a sync here would take
/// the kernel's report of an earlier put's failed write, which the commit must see.
fn append_or_rollback(
    file: &std::fs::File,
    deferred: bool,
    append: impl FnOnce(&std::fs::File) -> std::io::Result<()>,
) -> Result<u64, AppendFailure> {
    let offset = file
        .metadata()
        .map_err(|e| AppendFailure {
            message: e.to_string(),
            unknown_tail: false,
        })?
        .len();
    if let Err(error) = append(file) {
        let rollback = file
            .set_len(offset)
            .and_then(|_| if deferred { Ok(()) } else { file.sync_all() });
        return Err(match rollback {
            Ok(()) => AppendFailure {
                message: format!("append failed and was rolled back: {error}"),
                unknown_tail: false,
            },
            Err(failed) => AppendFailure {
                message: format!("append failed: {error}; rollback failed: {failed}"),
                unknown_tail: true,
            },
        });
    }
    Ok(offset)
}

/// Characters `a..b` of `s` (clamped), without collecting its characters.
fn char_range(s: &str, a: usize, b: usize) -> &str {
    if b <= a {
        return "";
    }
    let mut bounds = s.char_indices().map(|(i, _)| i).chain(std::iter::once(s.len()));
    let start = bounds.nth(a).unwrap_or(s.len());
    let end = bounds.nth(b - a - 1).unwrap_or(s.len());
    &s[start..end]
}

/// The character position of the first case-insensitive match of `q` (already lowercase).
fn find_ci(text: &str, q: &str) -> Option<usize> {
    if q.is_ascii() {
        let (t, n) = (text.as_bytes(), q.len());
        if n == 0 {
            return Some(0);
        }
        let b = (0..t.len().checked_sub(n)? + 1).find(|&i| t[i..i + n].eq_ignore_ascii_case(q.as_bytes()))?;
        return Some(text[..b].chars().count());
    }
    let lower = text.to_lowercase();
    let pos = lower.find(q)?;
    Some(lower[..pos].chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "aff-store-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    /// A put made again by the same request (a restore issues a put whose result was not
    /// committed) gets the key it already got, and writes nothing; another request gets the next.
    #[test]
    fn the_same_put_made_again_after_a_restore_gets_the_same_key() {
        let dir = Scratch::new();
        let store = Store::new(Some(dir.0.clone()));
        let put = |s: &Store, req: &str| {
            s.call_for("a", "store.put", &json!({"text": "note"}), Some(req))
                .unwrap()["key"]
                .clone()
        };
        assert_eq!(put(&store, "1:7"), "b1");
        let restored = Store::new(Some(dir.0.clone()));
        restored.load("a").unwrap();
        let file = restored.file_len("a").unwrap();
        assert_eq!(put(&restored, "1:7"), "b1");
        assert_eq!(restored.file_len("a").unwrap(), file, "nothing written");
        assert_eq!(
            restored.call("a", "store.list", &json!({})).unwrap()["keys"],
            json!(["b1"])
        );
        assert_eq!(put(&restored, "1:8"), "b2");
    }

    #[test]
    fn an_interrupted_append_can_be_followed_by_a_put_and_reload() {
        let record = "{\"key\":\"b2\",\"text\":\"😀payload\",\"next\":2}\n".as_bytes();
        for cut in 0..=record.len() {
            let dir = Scratch::new();
            let store = Store::new(Some(dir.0.clone()));
            store.call("a", "store.put", &json!({"text":"saved"})).unwrap();
            let home = store.layout().unwrap().dir("a").unwrap();
            // In a run, every instance's directory has its record, which names it.
            std::fs::write(home.join("instance.json"), json!({"id": "a"}).to_string()).unwrap();
            let path = home.join("store.jsonl");
            let prefix = std::fs::read(&path).unwrap();
            let file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
            let failed = append_or_rollback(&file, false, |mut file| {
                file.write_all(&record[..cut])?;
                Err(std::io::Error::other("injected append or sync failure"))
            })
            .err()
            .unwrap();
            assert!(!failed.unknown_tail);
            assert_eq!(std::fs::read(&path).unwrap(), prefix);
            assert_eq!(
                store.call("a", "store.put", &json!({"text":"next"})).unwrap()["key"],
                "b2"
            );
            let restored = Store::new(Some(dir.0.clone()));
            restored.load("a").unwrap();
            assert_eq!(
                restored.call("a", "store.list", &json!({})).unwrap()["keys"],
                json!(["b1", "b2"])
            );
            assert_eq!(
                restored.call("a", "store.get", &json!({"key":"b2"})).unwrap()["text"],
                "next"
            );
        }
        let read_only = std::fs::File::open("/dev/null").unwrap();
        assert!(
            append_or_rollback(&read_only, false, |mut f| f.write_all(b"no"))
                .err()
                .unwrap()
                .unknown_tail
        );
    }
    #[test]
    fn store_operations_share_only_their_own_lock_and_failed_puts_do_not_burn_keys() {
        let dir = Scratch::new();
        let store = Arc::new(Store::new(Some(dir.0.clone())));
        let a = store.space("a");
        let held = a.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let other = store.clone();
        let worker = std::thread::spawn(move || {
            other.call("b", "store.put", &json!({"text":"independent"})).unwrap();
            other.load("b").unwrap();
            tx.send(other.call("b", "store.get", &json!({"key":"b1"})).unwrap())
                .unwrap();
        });
        let answer = rx.recv_timeout(std::time::Duration::from_secs(2));
        drop(held);
        worker.join().unwrap();
        assert_eq!(answer.unwrap()["text"], "independent");
        // An open failure must leave the automatic key/counter uncommitted.
        let path = store.layout().unwrap().dir_or_new("a").unwrap().join("store.jsonl");
        std::fs::create_dir_all(&path).unwrap();
        assert!(store.call("a", "store.put", &json!({"text":"failed"})).is_err());
        std::fs::remove_dir(&path).unwrap();
        assert_eq!(
            store.call("a", "store.put", &json!({"text":"saved"})).unwrap()["key"],
            "b1"
        );
        std::fs::remove_file(&path).unwrap();
        store.load("a").unwrap();
        assert_eq!(store.call("a", "store.list", &json!({})).unwrap()["keys"], json!([]));
        // A write and its rollback both fail on this device (Linux's always-full device).
        // Quarantine only this space.
        if cfg!(target_os = "linux") {
            std::os::unix::fs::symlink("/dev/full", &path).unwrap();
            assert!(store.call("a", "store.put", &json!({"text":"failed"})).is_err());
            std::fs::remove_file(&path).unwrap();
            std::fs::File::create(&path).unwrap();
            assert!(
                store
                    .call("a", "store.put", &json!({"text":"blocked"}))
                    .unwrap_err()
                    .contains("disabled")
            );
        }
        store
            .call("b", "store.put", &json!({"text":"still independent"}))
            .unwrap();
        store.load("a").unwrap();
        assert_eq!(
            store.call("a", "store.put", &json!({"text":"recovered"})).unwrap()["key"],
            "b1"
        );
    }
}
