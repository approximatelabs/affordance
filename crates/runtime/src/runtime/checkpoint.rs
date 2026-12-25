//! Optional, verified recovery images. The complete input journal stays authoritative.
use super::{
    blobs::Blobs,
    host::{CompactConfig, durable::journal_filename},
    instance::{Instance, Persistence, recovery::Image},
};
use crate::View;
use affordance_library::sha256::{self, Sha256};
use serde::{
    Deserialize, Serialize,
    de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Value as J, json, value::RawValue};
use std::{
    collections::BTreeSet,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

/// 3: generational checkpoints carrying compaction metadata (`generation`, `compacted`,
/// `base_inputs`, `base_clock_ms`).
const FORMAT: u32 = 3;
const INTERVAL: usize = 256;
/// How much of the journal before an image's offset its check covers.
const TAIL: u64 = 64 << 10;

/// Filename for an instance's checkpoint at compaction generation `generation`.
pub(crate) fn checkpoint_filename(generation: u64) -> String {
    if generation == 0 {
        "checkpoint.json".to_owned()
    } else {
        format!("checkpoint.{generation}.json")
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    format: u32,
    identity: String,
    generation: u64,
    compacted: bool,
    base_inputs: usize,
    base_clock_ms: i64,
    offset: u64,
    /// The SHA-256 of the journal's last `TAIL` bytes before `offset`.
    tail: String,
    /// Every blob the journal before `offset` refers to (in `full` mode), or every blob
    /// referenced by `image` (in `compact` mode).
    blobs: Vec<String>,
    image: Image,
}
/// The file as written: the checksum is of `data`'s exact text. Reading it keeps `data` as text,
/// so a refused image is never built, and an accepted one is read straight into its types (a
/// `Value` tree of an image holds every token id as a separate string: ~25x the file).
#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(default)]
    checksum: J,
    #[serde(borrow)]
    data: Option<&'a RawValue>,
}
/// What a restore checks before it reads the image.
#[derive(Deserialize)]
struct Header<'a> {
    #[serde(default)]
    format: J,
    #[serde(default)]
    identity: J,
    #[serde(borrow)]
    image: Option<&'a RawValue>,
}
/// The first blob reference in a JSON text whose blob is missing: `Blobs::missing`, read from
/// the text without building it (strings are checked, object keys are not).
fn missing_in(blobs: &Blobs, json: &str) -> Result<Option<String>, String> {
    struct Seek<'b>(&'b Blobs);
    impl<'de> DeserializeSeed<'de> for Seek<'_> {
        type Value = Option<String>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            d.deserialize_any(self)
        }
    }
    impl<'de> Visitor<'de> for Seek<'_> {
        type Value = Option<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("JSON")
        }
        fn visit_str<E>(self, s: &str) -> Result<Self::Value, E> {
            Ok(self.0.missing_str(s))
        }
        fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut first = None;
            while let Some(found) = seq.next_element_seed(Seek(self.0))? {
                first = first.or(found);
            }
            Ok(first)
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut first = None;
            while map.next_key::<IgnoredAny>()?.is_some() {
                first = first.or(map.next_value_seed(Seek(self.0))?);
            }
            Ok(first)
        }
    }
    let mut de = serde_json::Deserializer::from_str(json);
    Seek(blobs).deserialize(&mut de).map_err(|e| e.to_string())
}

pub(super) struct Loaded {
    pub image: Image,
    pub offset: u64,
    pub refs: BTreeSet<String>,
    pub compacted: bool,
    pub base_inputs: usize,
}
/// Where the journal ends, and the latest step boundary found while replaying it.
#[derive(Default)]
pub(super) struct Seed {
    /// The input count of the image the agent was restored from (`None`: a full replay).
    pub saved: Option<usize>,
    pub bytes: u64,
    pub boundary: Option<(usize, u64)>,
    /// The blobs the journal refers to.
    pub refs: BTreeSet<String>,
    /// Logical input count already folded into the current generation's checkpoint.
    pub compacted_before_input: usize,
}

/// The blob references in a journal line (as JSON text: `"\u0000blob:<sha>:<bytes>:<chars>"`).
pub(super) fn refs_in(line: &str, into: &mut BTreeSet<String>) {
    const MARK: &str = "\\u0000blob:";
    let mut rest = line;
    while let Some(i) = rest.find(MARK) {
        let tail = &rest[i + MARK.len()..];
        let end = tail.find('"').unwrap_or(tail.len());
        // A reference is a whole JSON string of this shape. Text that only contains the mark (a
        // tool's output quoting another journal, where the backslash is itself escaped) is not
        // one, and must not make an image depend on a blob that does not exist.
        let opens_string = rest[..i].ends_with('"') && !rest[..i].ends_with("\\\"");
        let mut parts = tail[..end].split(':');
        let shaped = parts
            .next()
            .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            && parts
                .next()
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            && parts
                .next()
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            && parts.next().is_none();
        if opens_string && shaped {
            into.insert(format!("\0blob:{}", &tail[..end]));
        }
        rest = &tail[end..];
    }
}

/// The journal's bytes just before `offset`, hashed: an image belongs to this journal when they
/// match and `offset` ends a line. Reading the whole prefix would make every restore O(history);
/// the journal stays authoritative, and a full replay still reads all of it.
fn tail_hash(path: &Path, offset: u64) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if len < offset {
        return Err("checkpoint journal prefix is truncated".into());
    }
    let from = offset.saturating_sub(TAIL);
    let mut buffer = vec![0u8; (offset - from) as usize];
    file.seek(SeekFrom::Start(from)).map_err(|e| e.to_string())?;
    file.read_exact(&mut buffer).map_err(|e| e.to_string())?;
    if offset > 0 && buffer.last() != Some(&b'\n') {
        return Err("checkpoint cursor is not a complete journal boundary".into());
    }
    let mut hash = Sha256::new();
    hash.update(offset.to_le_bytes());
    hash.update(&buffer);
    Ok(sha256::hex(&hash.finalize()))
}

fn empty_tail_hash() -> String {
    let mut hash = Sha256::new();
    hash.update(0u64.to_le_bytes());
    sha256::hex(&hash.finalize())
}

/// Read the logical clock stored in `checkpoint.<generation>.json` (used on restore when the active
/// compacted journal tail is empty).
pub(super) fn read_clock_ms(dir: &Path, generation: u64) -> Option<i64> {
    #[derive(Deserialize)]
    struct ClockData {
        base_clock_ms: i64,
    }
    let file = std::fs::read(dir.join(checkpoint_filename(generation))).ok()?;
    let envelope: Envelope = serde_json::from_slice(&file).ok()?;
    let data = envelope.data?.get();
    if envelope.checksum.as_str() != Some(&crate::sha256_hex(data.as_bytes())) {
        return None;
    }
    serde_json::from_str::<ClockData>(data).ok().map(|d| d.base_clock_ms)
}

pub(super) fn load(
    dir: &Path,
    generation: u64,
    identity: &str,
    blobs: Option<&Blobs>,
) -> Result<Option<Loaded>, String> {
    let file = match std::fs::read(dir.join(checkpoint_filename(generation))) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let envelope: Envelope = serde_json::from_slice(&file).map_err(|e| e.to_string())?;
    let data = envelope.data.ok_or("checkpoint payload is missing")?.get();
    if envelope.checksum.as_str() != Some(&crate::sha256_hex(data.as_bytes())) {
        return Err("checkpoint checksum mismatch".into());
    }
    let header: Header = serde_json::from_str(data).map_err(|e| e.to_string())?;
    if header.format != json!(FORMAT) {
        return Err("checkpoint format changed".into());
    }
    if header.identity.as_str() != Some(identity) {
        return Err("checkpoint configuration changed".into());
    }
    let saved: Saved = serde_json::from_str(data).map_err(|e| e.to_string())?;
    if saved.generation != generation {
        return Err(format!(
            "checkpoint generation mismatch (file says {}, commit log says {generation})",
            saved.generation
        ));
    }
    if tail_hash(&dir.join(journal_filename(generation)), saved.offset)? != saved.tail {
        return Err("checkpoint journal prefix changed".into());
    }
    if let (Some(blobs), Some(image)) = (blobs, header.image)
        && let Some(missing) = missing_in(blobs, image.get())?
    {
        return Err(format!("checkpoint refers to missing blob {missing}"));
    }
    if let Some(missing) = blobs.and_then(|b| b.missing(&json!(saved.blobs))) {
        return Err(format!(
            "the journal refers to a missing blob ({missing}); copy the run's blobs/ directory with it"
        ));
    }
    Ok(Some(Loaded {
        image: saved.image,
        offset: saved.offset,
        refs: saved.blobs.into_iter().collect(),
        compacted: saved.compacted,
        base_inputs: saved.base_inputs,
    }))
}

pub(super) struct Checkpoint {
    dir: PathBuf,
    generation: u64,
    path: PathBuf,
    journal: PathBuf,
    identity: String,
    persistence: Persistence,
    compact: CompactConfig,
    secure_perms: bool,
    bytes: u64,
    /// The latest step boundary the agent kept: its input count and the journal's length there.
    boundary: Option<(usize, u64)>,
    /// The last input count an image was refused at (the next try waits an interval).
    refused: Option<usize>,
    /// A refusal was reported since the last image (one report per run of refusals).
    told: bool,
    saved: Option<usize>,
    compacted_before_input: usize,
    blocked_warned: bool,
    /// Last input count and reason compaction could not run (avoids re-attempting image capture on
    /// every input while blocked by non-imageable state).
    compact_refused: Option<(usize, &'static str)>,
    /// The blobs the journal refers to, and how many of them there were at the latest boundary.
    refs: BTreeSet<String>,
    boundary_refs: Option<BTreeSet<String>>,
}
impl Checkpoint {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        dir: &Path,
        generation: u64,
        identity: String,
        persistence: Persistence,
        compact: CompactConfig,
        secure_perms: bool,
        restored: Option<Seed>,
    ) -> Result<Self, String> {
        let journal = dir.join(journal_filename(generation));
        let seed = restored.unwrap_or_else(|| Seed {
            bytes: std::fs::metadata(&journal).map(|m| m.len()).unwrap_or(0),
            ..Seed::default()
        });
        Ok(Self {
            dir: dir.to_path_buf(),
            generation,
            path: dir.join(checkpoint_filename(generation)),
            journal,
            identity,
            persistence,
            compact,
            secure_perms,
            bytes: seed.bytes,
            boundary: seed.boundary,
            boundary_refs: seed.boundary.map(|_| seed.refs.clone()),
            refused: None,
            told: false,
            saved: seed.saved,
            compacted_before_input: seed.compacted_before_input,
            blocked_warned: false,
            compact_refused: None,
            refs: seed.refs,
        })
    }
    /// Current reason compaction is blocked, if any (surfaced in runtime status).
    pub fn blocked_reason(&self) -> Option<&'static str> {
        self.compact_refused.map(|(_, why)| why)
    }
    /// Called only after the exact input bytes have been appended and synced.
    pub fn appended(&mut self, line: &[u8]) {
        self.bytes += line.len() as u64;
        if let Ok(text) = std::str::from_utf8(line) {
            refs_in(text, &mut self.refs);
        }
    }
    /// After an input: if the agent kept a step boundary in it, that is where the journal ends now.
    pub fn handled(&mut self, agent: &Instance) {
        if let Some(n) = agent.boundary_inputs().filter(|n| *n == agent.journal_len())
            && self.boundary.map(|b| b.0) != Some(n)
        {
            self.boundary = Some((n, self.bytes));
            self.boundary_refs = Some(self.refs.clone());
        }
    }
    /// Write an image when one is due (every `INTERVAL` inputs, or `force`): of the agent if it is
    /// idle, else of its latest step boundary.
    /// `before_write` runs before the image is written (it syncs the blobs the image may name).
    /// Returns why the agent could not be imaged, the first time since its last image it could not.
    pub fn save(
        &mut self,
        agent: &Instance,
        view: &View,
        force: bool,
        before_write: &dyn Fn() -> Result<(), String>,
    ) -> Result<Option<&'static str>, String> {
        match self.prepare(agent, view, force)? {
            Due::Nothing(why) => Ok(why),
            Due::Image(image) => {
                before_write()?;
                image.write()?;
                self.wrote(&image);
                Ok(None)
            }
        }
    }
    /// The image `image` is on disk.
    pub fn wrote(&mut self, image: &Ready) {
        self.saved = Some(image.inputs);
        self.told = false;
    }
    /// The image that is due, ready to write, without writing it: a caller with several
    /// instances to image (a worker that is stopping) writes them all at once. The blobs it may
    /// name are synced before it is written.
    pub fn prepare(&mut self, agent: &Instance, view: &View, force: bool) -> Result<Due, String> {
        let count = agent.journal_len();
        let since = self.saved.max(self.refused).unwrap_or(0);
        if self.saved == Some(count)
            || self.refused == Some(count)
            || (!force && count.saturating_sub(since) < INTERVAL)
        {
            return Ok(Due::Nothing(None));
        }
        let idle = if agent.quiescent() {
            agent.checkpoint_image(view)
        } else {
            Err("work is in progress")
        };
        let why = idle.as_ref().err().copied();
        let chosen = idle
            .ok()
            .map(|image| (count, self.bytes, image, self.refs.clone()))
            .or_else(|| {
                let (n, bytes) = self.boundary.filter(|(n, _)| self.saved.is_none_or(|s| *n > s))?;
                agent
                    .boundary_image(view)
                    .filter(|image| image.inputs() == n)
                    .map(|image| (n, bytes, image, self.boundary_refs.clone().unwrap_or_default()))
            });
        let Some((inputs, offset, image, blobs)) = chosen else {
            self.refused = Some(count);
            return Ok(Due::Nothing(why.filter(|_| !std::mem::replace(&mut self.told, true))));
        };
        let base_clock_ms = image.clock_ms();
        let blobs_vec: Vec<String> = if self.persistence == Persistence::Compact {
            let image_json = serde_json::to_string(&image).map_err(|e| e.to_string())?;
            let mut live = BTreeSet::new();
            refs_in(&image_json, &mut live);
            live.into_iter().collect()
        } else {
            blobs.into_iter().collect()
        };
        // Written as text, never as a `Value` tree (see `Envelope`).
        let data = serde_json::to_string(&Saved {
            format: FORMAT,
            identity: self.identity.clone(),
            generation: self.generation,
            compacted: self.generation > 0,
            base_inputs: self.compacted_before_input,
            base_clock_ms,
            offset,
            tail: tail_hash(&self.journal, offset)?,
            blobs: blobs_vec,
            image,
        })
        .map_err(|e| e.to_string())?;
        // With AFFORDANCE_VERIFY_IMAGES set (the test suite sets it), an image of an idle agent
        // is read back, as a restore would read it, and the agent it gives is compared with the
        // one it was taken from: the same state, the same outstanding work, the same counters.
        // Every image any test writes is checked this way, whatever the test is about.
        // (An image of a step boundary is of an earlier moment than the live agent, even within
        // the same input: it is checked by the tests that restore from one.)
        if why.is_none() && std::env::var_os("AFFORDANCE_VERIFY_IMAGES").is_some() {
            verify_saved_image(&data, agent, view, inputs)?;
        }
        let envelope = format!(
            "{{\"checksum\":\"{}\",\"data\":{data}}}",
            crate::sha256_hex(data.as_bytes())
        );
        Ok(Due::Image(Ready {
            path: self.path.clone(),
            envelope,
            inputs,
            secure_perms: self.secure_perms,
        }))
    }

    /// Check whether a `compact` instance is due for a rolling generation rotation, and if so
    /// build the next generation's authoritative checkpoint and tail slice.
    pub fn prepare_compaction(&mut self, agent: &Instance, view: &View, force: bool) -> Result<CompactDue, String> {
        if self.persistence != Persistence::Compact {
            return Ok(CompactDue::Nothing);
        }
        let count = agent.journal_len();
        if self.compacted_before_input == count && self.bytes == 0 {
            return Ok(CompactDue::Nothing);
        }
        let inputs_since = count.saturating_sub(self.compacted_before_input);
        let due_inputs = inputs_since >= self.compact.every_inputs.max(1);
        let due_bytes = self.bytes >= self.compact.max_journal_bytes.max(1);
        if !force && !due_inputs && !due_bytes {
            return Ok(CompactDue::Nothing);
        }
        // Back off after a refusal until another `every_inputs` interval passes or a new step
        // boundary arrives, so non-imageable state does not retry full image capture every input.
        if !force
            && let Some((at, _)) = self.compact_refused
            && count < at.saturating_add(self.compact.every_inputs.max(1))
            && self.boundary.is_none_or(|(n, _)| n <= at)
        {
            return Ok(CompactDue::Nothing);
        }
        let idle = if agent.quiescent() {
            agent.checkpoint_image(view)
        } else {
            Err("work is in progress")
        };
        let why = idle.as_ref().err().copied();
        let chosen = idle.ok().map(|image| (count, self.bytes, image)).or_else(|| {
            let (n, offset) = self.boundary.filter(|(n, _)| *n > self.compacted_before_input)?;
            agent
                .boundary_image(view)
                .filter(|image| image.inputs() == n)
                .map(|image| (n, offset, image))
        });
        let Some((inputs, offset, image)) = chosen else {
            let reason = why.unwrap_or("work is in progress");
            self.compact_refused = Some((count, reason));
            let warn_at = self.compact.max_journal_bytes.max(1).saturating_mul(2);
            if self.bytes >= warn_at && !std::mem::replace(&mut self.blocked_warned, true) {
                return Ok(CompactDue::Blocked(reason));
            }
            return Ok(CompactDue::Nothing);
        };
        self.compact_refused = None;
        let tail_bytes = if offset < self.bytes {
            let mut f = std::fs::File::open(&self.journal).map_err(|e| format!("{}: {e}", self.journal.display()))?;
            f.seek(SeekFrom::Start(offset))
                .map_err(|e| format!("{}: {e}", self.journal.display()))?;
            let mut buf = vec![0u8; (self.bytes - offset) as usize];
            f.read_exact(&mut buf)
                .map_err(|e| format!("{}: {e}", self.journal.display()))?;
            buf
        } else {
            Vec::new()
        };
        let new_gen = self.generation + 1;
        let base_clock_ms = image.clock_ms();
        let image_json = serde_json::to_string(&image).map_err(|e| e.to_string())?;
        let mut live_refs = BTreeSet::new();
        refs_in(&image_json, &mut live_refs);
        let data = serde_json::to_string(&Saved {
            format: FORMAT,
            identity: self.identity.clone(),
            generation: new_gen,
            compacted: true,
            base_inputs: inputs,
            base_clock_ms,
            offset: 0,
            tail: empty_tail_hash(),
            blobs: live_refs.iter().cloned().collect(),
            image,
        })
        .map_err(|e| e.to_string())?;
        if why.is_none() && std::env::var_os("AFFORDANCE_VERIFY_IMAGES").is_some() {
            verify_saved_image(&data, agent, view, inputs)?;
        }
        let envelope = format!(
            "{{\"checksum\":\"{}\",\"data\":{data}}}",
            crate::sha256_hex(data.as_bytes())
        );
        Ok(CompactDue::Ready(CompactionPlan {
            old_gen: self.generation,
            new_gen,
            checkpoint_path: self.dir.join(checkpoint_filename(new_gen)),
            journal_path: self.dir.join(journal_filename(new_gen)),
            envelope,
            tail_bytes,
            base_inputs: inputs,
            live_refs,
            secure_perms: self.secure_perms,
        }))
    }

    /// Advance checkpoint state after `commit.jsonl` has durably promoted `plan.new_gen`.
    pub fn committed_rotation(&mut self, plan: &CompactionPlan) {
        self.generation = plan.new_gen;
        self.path = plan.checkpoint_path.clone();
        self.journal = plan.journal_path.clone();
        self.bytes = plan.tail_bytes.len() as u64;
        self.saved = Some(plan.base_inputs);
        self.compacted_before_input = plan.base_inputs;
        self.boundary = None;
        self.boundary_refs = None;
        self.refused = None;
        self.told = false;
        self.blocked_warned = false;
        self.compact_refused = None;
        self.refs = plan.live_refs.clone();
        if let Ok(text) = std::str::from_utf8(&plan.tail_bytes) {
            refs_in(text, &mut self.refs);
        }
    }
}

fn verify_saved_image(data: &str, agent: &Instance, view: &View, inputs: usize) -> Result<(), String> {
    let read: Saved = serde_json::from_str(data).map_err(|e| format!("image verification: {e}"))?;
    let blobs = agent.blobs_handle();
    let persistence = agent.persistence;
    let restored = read.image.restore(agent.cfg.clone(), view, |a| {
        a.persistence = persistence;
        if let Some(b) = blobs {
            a.set_blobs(b);
        }
    })?;
    let differs = if restored.state() != agent.state() {
        Some("state")
    } else if restored.outstanding() != agent.outstanding() {
        Some("outstanding work")
    } else if restored.metrics != agent.metrics {
        Some("counters")
    } else {
        None
    };
    if let Some(what) = differs {
        panic!(
            "image verification: the agent restored from the image written at input {inputs} differs from the live one in its {what}"
        );
    }
    Ok(())
}

/// What `Checkpoint::prepare_compaction` found.
pub enum CompactDue {
    Nothing,
    Blocked(&'static str),
    Ready(CompactionPlan),
}

/// Prepared files for rotating a `compact` instance from `old_gen` to `new_gen`.
pub struct CompactionPlan {
    pub old_gen: u64,
    pub new_gen: u64,
    pub checkpoint_path: PathBuf,
    pub journal_path: PathBuf,
    pub envelope: String,
    pub tail_bytes: Vec<u8>,
    pub base_inputs: usize,
    pub live_refs: BTreeSet<String>,
    pub secure_perms: bool,
}

impl CompactionPlan {
    pub fn write_checkpoint(&self) -> Result<(), String> {
        super::host::atomic_bytes_mode(
            &self.checkpoint_path,
            self.envelope.as_bytes(),
            self.secure_perms.then_some(0o600),
        )
    }
}

/// What `Cache::prepare` found.
pub enum Due {
    /// No image now; with a reason, the first time since the last image that there could be none.
    Nothing(Option<&'static str>),
    Image(Ready),
}

/// A recovery image ready to be written.
pub struct Ready {
    path: PathBuf,
    envelope: String,
    inputs: usize,
    secure_perms: bool,
}
impl Ready {
    /// Write it in place of the last one, durably.
    pub fn write(&self) -> Result<(), String> {
        super::host::atomic_bytes_mode(&self.path, self.envelope.as_bytes(), self.secure_perms.then_some(0o600))
    }
}
