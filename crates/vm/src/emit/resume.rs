//! A layout that goes on from the last one. A conversation grows at its end, so most of what a
//! layout writes is what the last one wrote: every token, span and mark before the first item
//! that changed. `Live::lay_out` keeps those and lays out the rest.
//!
//! It can go on only from a `Place`: a point between two items where no text waits to be encoded
//! (text on both sides of it would be encoded together) and nothing before it can still change.
//! What was laid out before a place depends only on the items before it, the tokenizer, and the
//! few settings `KeptLayout` names.

use super::{Item, Live, OpenSpan, Out, RunCache, Seg, Span, SpanKind, SpanSpec};
use crate::Rendered;
use crate::value::Value;
use std::ops::Range;
use std::rc::Rc;

/// From what length on things are kept for the next render to go on from, in tokens (`RunCache`).
/// Tests set shorter ones, so that short documents go on from each other too.
#[derive(Clone, Copy)]
pub(crate) struct Lengths {
    /// The shortest layout kept. A shorter one takes less time to lay out again from its cached
    /// runs than to keep.
    pub layout: usize,
    /// How far apart the places are where a layout can go on, at least.
    pub place: usize,
    /// The shortest run of ids whose decoded text is kept (`turns::LongRun`).
    pub run: usize,
}

impl Default for Lengths {
    fn default() -> Self {
        Lengths {
            layout: 4096,
            place: 1024,
            run: 1024,
        }
    }
}

#[cfg(test)]
impl Lengths {
    /// As short as they can be.
    pub(crate) const SHORT: Lengths = Lengths {
        layout: 1,
        place: 1,
        run: 2,
    };
}

/// The largest buffer for a run, in bytes, that a run cache keeps between layouts.
const KEPT_RUN: usize = 64 << 10;

/// Where a layout can go on: how much it had written when the items before `item` were laid out,
/// and what it was in the middle of.
struct Place {
    /// Counted from the first item laid out.
    item: usize,
    ids: usize,
    spans: usize,
    marks: usize,
    segs: usize,
    open: Vec<OpenSpan>,
    strip_next_ws: bool,
    started: bool,
}

/// All that an outermost box held, when it shows only some of it. The places inside the box count
/// tokens and spans as they were before the cut.
pub(super) struct Uncut {
    places: Range<usize>,
    ids_at: usize,
    ids: Vec<u32>,
    spans_at: usize,
    spans: Vec<Span>,
}

/// The places of a layout being made.
#[derive(Default)]
pub(super) struct Places {
    list: Vec<Place>,
    uncut: Vec<Uncut>,
    /// The next place is at this many tokens, or past it.
    next: usize,
}

impl Places {
    pub(super) fn len(&self) -> usize {
        self.list.len()
    }

    /// A box that held `ids` from `ids_at`, and `spans` from `spans_at`, hides some of them. The
    /// places inside it, from `from`, hold with what it held; inside another box (`nested`), whose
    /// own content is now what this one shows, they do not hold.
    pub(super) fn cut(
        &mut self,
        from: usize,
        nested: bool,
        (ids_at, ids): (usize, &[u32]),
        (spans_at, spans): (usize, &[Span]),
    ) {
        if nested {
            self.list.truncate(from);
        } else if from < self.list.len() {
            self.uncut.push(Uncut {
                places: from..self.list.len(),
                ids_at,
                ids: ids.to_vec(),
                spans_at,
                spans: spans.to_vec(),
            });
        }
        self.next = 0;
    }
}

/// A layout kept for the next one to go on from.
pub(crate) struct KeptLayout {
    tokenizer: String,
    safe: bool,
    window: Option<usize>,
    in_prompt: bool,
    items: Rc<Vec<Item>>,
    /// The first of `items` it laid out.
    from: usize,
    laid: Rc<Rendered>,
    marks: Vec<(usize, bool)>,
    segs: Vec<Seg>,
    places: Vec<Place>,
    uncut: Vec<Uncut>,
}

impl KeptLayout {
    /// This layout up to the last place that a layout of `items` by `live` shares with it; None
    /// when they share none.
    pub(crate) fn shared(mut self, live: &Live, items: &[Item]) -> Option<KeptLayout> {
        if self.tokenizer != live.enc.identity
            || (self.safe, self.window, self.in_prompt) != (live.safe, live.window, live.in_prompt)
        {
            return None;
        }
        let same = items
            .iter()
            .zip(&self.items[self.from..])
            .take_while(|(a, b)| same_item(a, b))
            .count();
        self.places.truncate(self.places.partition_point(|p| p.item <= same));
        (!self.places.is_empty()).then_some(self)
    }

    /// The first of the items it laid out.
    pub(crate) fn from(&self) -> usize {
        self.from
    }

    /// Whether it starts as `items` do.
    pub(crate) fn starts_as(&self, items: &[Item]) -> bool {
        matches!((items.first(), self.items.get(self.from)), (Some(a), Some(b)) if same_item(a, b))
    }
}

/// Whether two items lay out the same, spans and what they carry included.
fn same_item(a: &Item, b: &Item) -> bool {
    match (a, b) {
        (Item::Text(a), Item::Text(b)) => Rc::ptr_eq(a, b) || a == b,
        (Item::Tok(a), Item::Tok(b)) => a == b,
        (Item::Tokens(a, sa), Item::Tokens(b, sb)) => {
            (Rc::ptr_eq(a, b) || a == b)
                && (Rc::ptr_eq(sa, sb)
                    || (sa.len() == sb.len() && sa.iter().zip(sb.iter()).all(|(a, b)| same_span(a, b))))
        }
        (Item::Open(a), Item::Open(b)) => Rc::ptr_eq(a, b) || same_spec(a, b),
        (Item::Close, Item::Close) | (Item::Segment, Item::Segment) => true,
        _ => false,
    }
}

fn same_span(a: &Span, b: &Span) -> bool {
    (a.start, a.end, a.straddle) == (b.start, b.end, b.straddle)
        && a.label == b.label
        && a.kind == b.kind
        && same_json(&a.meta, &b.meta)
}

fn same_spec(a: &SpanSpec, b: &SpanSpec) -> bool {
    // A scroll box and a graded one hold specs of their own, which are not compared here.
    let plain =
        |kind: &SpanKind| !matches!(kind, SpanKind::Box { scroll, graded, .. } if scroll.is_some() || graded.is_some());
    a.label == b.label && plain(&a.kind) && a.kind == b.kind && same_json(&a.meta, &b.meta)
}

/// Two JSON values with the same keys in the same order and the same values: equal as they print
/// (`0.0` and `-0.0` are equal numbers and different text, and JSON maps compare without order).
pub(crate) fn same_json(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    use serde_json::Value as J;
    match (a, b) {
        (J::Object(a), J::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|((ka, va), (kb, vb))| ka == kb && same_json(va, vb))
        }
        (J::Array(a), J::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_json(a, b)),
        (J::Number(a), J::Number(b)) => a == b && (!a.is_f64() || a.to_string() == b.to_string()),
        _ => a == b,
    }
}

/// `AFFORDANCE_RENDER_VERIFY`: check that a layout that went on from the last is the whole layout.
fn verify() -> bool {
    static VERIFY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *VERIFY.get_or_init(|| std::env::var_os("AFFORDANCE_RENDER_VERIFY").is_some())
}

/// Room to grow into, for a buffer that is copied to be added to.
fn copied<T: Clone>(from: &[T]) -> Vec<T> {
    let mut to = Vec::with_capacity(from.len() + from.len() / 8 + 64);
    to.extend_from_slice(from);
    to
}

impl<'e> Live<'e> {
    /// Lay out a document: its root, then the empty spans of `tail`. It goes on from the last
    /// document laid out with the same run cache, if that one starts the same way.
    pub(crate) fn document(&mut self, root: &Value, tail: &[Rc<SpanSpec>]) -> Result<Rc<Rendered>, String> {
        self.run = std::mem::take(&mut self.cache.run);
        let laid = match root {
            Value::Frag(items) if self.cache.enabled && !self.piecewise => {
                let last = self.cache.last_layout().and_then(|l| l.shared(self, items));
                let whole = last.is_none();
                if whole {
                    self.start_whole();
                }
                let (laid, kept) = self.lay_out(items, 0..items.len(), tail, last)?;
                self.cache.keep_layout(kept, whole);
                laid
            }
            _ => {
                self.start_whole();
                crate::interp::emit_child(root, self)?;
                Rc::new(self.tail(tail)?)
            }
        };
        self.cache.laid_ids = laid.ids.len();
        if self.run.capacity() <= KEPT_RUN {
            self.cache.run = std::mem::take(&mut self.run);
        }
        Ok(laid)
    }

    /// A document is laid out from its start, into about the room the last one took.
    fn start_whole(&mut self) {
        self.cache.whole_layout();
        self.ids.reserve(self.cache.laid_ids + self.cache.laid_ids / 8 + 256);
    }

    /// The empty spans after a document's items, and the end of the layout.
    fn tail(&mut self, tail: &[Rc<SpanSpec>]) -> Result<Rendered, String> {
        for spec in tail {
            self.open(spec.clone());
            self.close()?;
        }
        self.end()?;
        Ok(Rendered {
            ids: std::mem::take(&mut self.ids),
            spans: std::mem::take(&mut self.spans),
            mounted: vec![],
        })
    }

    /// Lay out `items[within]`, then the empty spans of `tail`. `last` is the part of an earlier
    /// layout to go on from (`KeptLayout::shared`). With the result comes what the next layout can
    /// go on from, when the run cache keeps things and this one is long enough.
    pub(crate) fn lay_out(
        &mut self,
        items: &Rc<Vec<Item>>,
        within: Range<usize>,
        tail: &[Rc<SpanSpec>],
        last: Option<KeptLayout>,
    ) -> Result<(Rc<Rendered>, Option<KeptLayout>), String> {
        let laid = &items[within.clone()];
        let resumed = last.is_some();
        let start = match last {
            Some(last) => self.go_on(last),
            None => {
                self.places = self.cache.enabled.then(|| Places {
                    next: self.cache.lengths.place,
                    ..Default::default()
                });
                0
            }
        };
        for (i, item) in laid.iter().enumerate().skip(start) {
            self.item(item)?;
            self.place(i + 1);
        }
        let out = Rc::new(self.tail(tail)?);
        if resumed && verify() {
            let mut cache = RunCache::new(false);
            let mut whole = Live::new(self.enc, &mut cache);
            (whole.safe, whole.window) = (self.safe, self.window);
            (whole.started, whole.in_prompt) = (self.in_prompt, self.in_prompt);
            whole.replay(laid)?;
            let whole = whole.tail(tail)?;
            assert!(
                whole.ids == out.ids,
                "a layout that went on from the last differs from the whole one"
            );
            assert_eq!(
                whole.spans, out.spans,
                "spans that went on from the last layout differ from the whole one's"
            );
        }
        let places = self.places.take().unwrap_or_default();
        let kept = (!places.list.is_empty() && out.ids.len() >= self.cache.lengths.layout).then(|| KeptLayout {
            tokenizer: self.enc.identity.clone(),
            safe: self.safe,
            window: self.window,
            in_prompt: self.in_prompt,
            items: items.clone(),
            from: within.start,
            laid: out.clone(),
            marks: std::mem::take(&mut self.marks),
            segs: std::mem::take(&mut self.segs),
            places: places.list,
            uncut: places.uncut,
        });
        Ok((out, kept))
    }

    /// Take what `last` wrote before its last place, and be where it was there. The item to go on
    /// with.
    fn go_on(&mut self, last: KeptLayout) -> usize {
        let KeptLayout {
            laid,
            mut marks,
            mut segs,
            places,
            mut uncut,
            ..
        } = last;
        let at = places.len() - 1;
        let place = &places[at];
        // A box that shows only some of its content is open again: what it held comes back.
        let inside = uncut
            .iter()
            .position(|u| u.places.contains(&at))
            .map(|i| uncut.swap_remove(i));
        uncut.retain(|u| u.places.end <= at);
        let (ids, spans) = inside
            .as_ref()
            .map_or((place.ids, place.spans), |u| (u.ids_at, u.spans_at));
        (self.ids, self.spans) = match Rc::try_unwrap(laid) {
            Ok(mut laid) => {
                laid.ids.truncate(ids);
                laid.spans.truncate(spans);
                (laid.ids, laid.spans)
            }
            Err(laid) => (copied(&laid.ids[..ids]), copied(&laid.spans[..spans])),
        };
        if let Some(u) = inside {
            self.ids.extend_from_slice(&u.ids[..place.ids - u.ids_at]);
            self.spans.extend_from_slice(&u.spans[..place.spans - u.spans_at]);
        }
        marks.truncate(place.marks);
        segs.truncate(place.segs);
        (self.marks, self.segs) = (marks, segs);
        self.open = place.open.clone();
        self.strip_next_ws = place.strip_next_ws;
        self.started = place.started;
        let (item, next) = (place.item, place.ids + self.cache.lengths.place);
        self.places = Some(Places {
            list: places,
            uncut,
            next,
        });
        item
    }

    /// Note that layout can go on here, before `item`, if it can and the last such place is far
    /// enough back.
    fn place(&mut self, item: usize) {
        let here = self.ids.len();
        if self.places.as_ref().is_none_or(|p| here < p.next)
            || !self.run.is_empty()
            || self.hidden_depth > 0
            || self.capture.is_some()
            || !self.positions.is_empty()
        {
            return;
        }
        // With no text waiting, every mark so far stands where it is, and so do the spans.
        self.flush();
        self.resolve_spans();
        let place = Place {
            item,
            ids: here,
            spans: self.spans.len(),
            marks: self.marks.len(),
            segs: self.segs.len(),
            open: self.open.clone(),
            strip_next_ws: self.strip_next_ws,
            started: self.started,
        };
        if let Some(places) = &mut self.places {
            places.list.push(place);
            places.next = here + self.cache.lengths.place;
        }
    }
}

/// How many items `a` and `b` start with in common: ids of two prompts, or bytes of their text.
pub(crate) fn shared<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    // Slices this long are compared many items at a time.
    const CHUNK: usize = 512;
    let n = a.len().min(b.len());
    let mut at = 0;
    while at + CHUNK <= n && a[at..at + CHUNK] == b[at..at + CHUNK] {
        at += CHUNK;
    }
    at + a[at..n].iter().zip(&b[at..n]).take_while(|(a, b)| a == b).count()
}

#[cfg(test)]
mod tests {
    use super::super::random::{Document, Rng, merging_encoder};
    use super::*;
    use crate::emit::{Clip, Drop, Size};
    use serde_json::json;

    /// `items` laid out by `live`'s settings, as its ids and spans, or what refused them.
    fn laid(mut live: Live, items: &Rc<Vec<Item>>, tail: &[Rc<SpanSpec>]) -> Result<(Vec<u32>, Vec<Span>), String> {
        let laid = live.document(&Value::Frag(items.clone()), tail)?;
        Ok((laid.ids.clone(), laid.spans.clone()))
    }

    #[test]
    fn a_layout_that_goes_on_from_the_last_is_the_whole_layout() {
        let enc = merging_encoder();
        let (mut looked_up, mut in_all) = (0, 0);
        for seed in 1..1500 {
            let mut r = Rng::new(seed);
            let (mut safe, mut window) = (r.next(2) == 0, (r.next(3) > 0).then(|| r.next(400)));
            let mut cache = RunCache::with_lengths(Lengths::SHORT);
            let mut document = Document::new(&mut r);
            for step in 0..8 {
                let (items, tail) = (document.items(), Document::tail(&mut r));
                let set = |mut live: Live<'_>| {
                    (live.safe, live.window) = (safe, window);
                    laid(live, &items, &tail)
                };
                if r.next(2) == 0 {
                    cache.next_generation();
                }
                let before = cache.hits + cache.misses;
                let kept = set(Live::new(&enc, &mut cache));
                looked_up += cache.hits + cache.misses - before;
                let mut fresh = RunCache::with_lengths(Lengths::SHORT);
                let whole = set(Live::new(&enc, &mut fresh));
                in_all += fresh.hits + fresh.misses;
                assert_eq!(kept, whole, "seed {seed} step {step}");
                match r.next(20) {
                    0 => safe = !safe,
                    1 => window = Some(r.next(400)),
                    _ => document.change(&mut r),
                }
            }
        }
        assert!(
            looked_up * 3 < in_all * 2,
            "{looked_up} of {in_all} runs: nothing was gone on from"
        );
    }

    /// The same with the lengths that agents use: a history of 6,000 tokens that grows, changes near its end
    /// and changes at its start.
    #[test]
    fn a_long_history_goes_on_from_the_last_with_the_lengths_agents_use() {
        let enc = merging_encoder();
        let mut cache = RunCache::new(true);
        let mut lay_out = |items: &Rc<Vec<Item>>| {
            let before = cache.hits + cache.misses;
            let kept = laid(Live::new(&enc, &mut cache), items, &[]).unwrap();
            let whole = laid(Live::new(&enc, &mut RunCache::new(false)), items, &[]).unwrap();
            assert_eq!(kept, whole);
            assert!(kept.0.len() > 5_000, "{} tokens", kept.0.len());
            cache.hits + cache.misses - before
        };
        let long = |turns, first: &str, last: &str| {
            let mut items = history(turns, 1_000_000).to_vec();
            items[2] = Item::Text(first.into());
            let end = items.len() - 1;
            items[end - 3] = Item::Text(last.into());
            Rc::new(items)
        };
        assert_eq!(lay_out(&long(600, "first", "last")), 600);
        // A place where a layout can go on is at most about 1,024 tokens back: some 100 messages.
        for (turns, last) in [(601, "last"), (601, "other"), (603, "other"), (602, "last")] {
            let looked_up = lay_out(&long(turns, "first", last));
            assert!(looked_up < 130, "{looked_up} runs for {turns} messages");
        }
        assert_eq!(lay_out(&long(602, "changed", "last")), 602);
    }

    /// A box around `turns` messages, each a run of text between two control tokens.
    fn history(turns: usize, max_tokens: usize) -> Rc<Vec<Item>> {
        let mut items = vec![Item::Open(Rc::new(SpanSpec {
            label: "history".into(),
            kind: SpanKind::Box {
                max_tokens: Some(Size::Tokens(max_tokens)),
                tok_size: None,
                clip: Clip::End,
                pad: None,
                more: Some("[{hidden} hidden]".into()),
                drop: Drop::Start,
                drop_step: None,
                scroll: None,
                graded: None,
            },
            meta: json!({}),
        }))];
        for i in 0..turns {
            items.extend([
                Item::Tok(273),
                Item::Text(format!("message {i}").into()),
                Item::Tok(274),
                Item::Segment,
            ]);
        }
        items.push(Item::Close);
        Rc::new(items)
    }

    /// How many runs of text laying out `after` looks up, once `before` has been.
    fn runs_after(before: &Rc<Vec<Item>>, after: &Rc<Vec<Item>>) -> usize {
        let (enc, mut cache) = (merging_encoder(), RunCache::with_lengths(Lengths::SHORT));
        laid(Live::new(&enc, &mut cache), before, &[]).unwrap();
        let runs = cache.hits + cache.misses;
        laid(Live::new(&enc, &mut cache), after, &[]).unwrap();
        cache.hits + cache.misses - runs
    }

    #[test]
    fn a_history_that_grew_is_laid_out_from_where_it_grew() {
        assert_eq!(runs_after(&history(100, 10_000), &history(102, 10_000)), 2);
        // Also when the box shows only its newest messages.
        assert_eq!(runs_after(&history(100, 200), &history(102, 200)), 2);
        // Another limit is another box: all of it is laid out again.
        assert_eq!(runs_after(&history(100, 200), &history(102, 201)), 102);
    }
}
