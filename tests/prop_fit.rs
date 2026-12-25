//! What holds for every box, tried on generated ones: what a box shows of content over its limit
//! (`crates/vm/src/fit.rs`), and what it lays out through an app.
use crate::tokenizer;
use affordance::View;
use affordance::emit::RunCache;
use affordance_test_support::tape::{Tape, check};
use serde_json::json;

// The engine keeps this file to itself, and it stands alone (Verus reads it as a crate): the
// functions layout calls are tried here as they are.
#[allow(dead_code)]
#[path = "../crates/vm/src/fit.rs"]
mod fit;

use fit::{Clip, Drop};

const DROPS: [Drop; 3] = [Drop::Start, Drop::End, Drop::Children];
const CLIPS: [Clip; 4] = [Clip::End, Clip::Start, Clip::Middle, Clip::Elide];

/// What every property here is tried with.
#[test]
fn a_tape_makes_the_same_values_again_and_a_failure_is_made_small() {
    affordance_test_support::tape::run_self_tests();
}

/// Mostly small numbers, some at the ends of what a number can be.
fn size(t: &mut Tape, most: usize) -> usize {
    match t.pick(12) {
        11 => usize::MAX - t.pick(4),
        10 => usize::MAX / 2 + t.pick(4),
        _ => t.usize_range(0, most),
    }
}

/// Item boundaries: up to 8 items, none empty, from 0.
fn bounds(t: &mut Tape) -> Vec<usize> {
    let mut at = 0;
    let ends = t.vec_of(8, |t| {
        at += t.usize_range(1, 20);
        at
    });
    [vec![0], ends].concat()
}

fn ids(t: &mut Tape, most: usize) -> Vec<u32> {
    t.vec_of(most, |t| t.pick(50) as u32)
}

/// The fewest items a drop box keeps.
fn least(drop: Drop, items: usize) -> usize {
    match drop {
        Drop::Children => 0,
        _ => items.min(1),
    }
}

/// The calls layout makes when it closes a box, with what it gets from elsewhere left open: the
/// content, the limit, the policy, and the tokenizer's answers (the marker, and its length at its
/// longest).
#[test]
fn a_box_emits_at_most_its_limit_and_exactly_what_it_shows_its_marker_and_its_padding() {
    check(|t| {
        let content = ids(t, 40);
        let n = content.len();
        let tok_size = t.one_in(3).then(|| t.usize_range(0, 60));
        let max_tokens = (!t.one_in(5)).then(|| size(t, 50));
        let (drops, scroll) = (t.bool(), t.one_in(4).then(|| size(t, 50)));
        // Boundaries never decrease, and may repeat (an item can be empty); as measured they may be
        // anything (a result is measured at another size than it is shown at).
        let mut at = 0;
        let mut offsets = vec![0];
        offsets.extend(t.vec_of(6, |t| {
            at += t.usize_range(0, n - at);
            at
        }));
        let measured_at: Vec<usize> = offsets.iter().map(|_| size(t, 60)).collect();
        let measured = if drops { size(t, 60) } else { n };
        let (more, reserve, step) = (ids(t, 12), size(t, 14), size(t, 20));
        let (drop, clip) = (*t.choose(&DROPS), *t.choose(&CLIPS));
        let pad = t.bool().then_some(7777);

        let room = fit::room(&content, measured, tok_size, max_tokens, scroll.is_some());
        let shown = match (room.over(), scroll) {
            (None, _) => room.whole(),
            (Some(_), Some(offset)) => room.scroll(reserve, offset).0,
            (Some(_), None) if drops => room.drop(&offsets, &measured_at, reserve, drop, step).0,
            (Some(_), None) => room.clip(reserve, clip),
        };
        let (out, ranges) = shown.assemble(&more, pad);
        if let Some(limit) = tok_size.or(max_tokens) {
            assert!(out.len() <= limit, "{} tokens in a box of {limit}", out.len());
        }
        // Each range of the content is in the output where it says, in order; between them is the
        // start of the marker, once, and after them padding up to a fixed size.
        let (mut end, mut from, mut kept, mut rest) = (0, 0, 0, vec![]);
        for &(a, b, at) in &ranges {
            assert!(from <= a && a <= b && b <= n && at >= end, "{ranges:?}");
            assert_eq!(out[at..at + b - a], content[a..b]);
            rest.extend_from_slice(&out[end..at]);
            (from, kept, end) = (b, kept + b - a, at + b - a);
        }
        rest.extend_from_slice(&out[end..]);
        assert_eq!(kept, shown.shown_tokens());
        let marker = rest.iter().zip(&more).take_while(|(a, b)| a == b).count();
        let padding = &rest[marker..];
        assert!(padding.iter().all(|id| Some(*id) == pad), "{rest:?} is not {more:?}");
        assert!(padding.is_empty() || Some(out.len()) == tok_size);
        if let (Some(size), Some(_)) = (tok_size, pad) {
            assert_eq!(out.len(), size);
        }
    });
}

#[test]
fn a_cut_keeps_the_items_on_its_side_and_fits_unless_only_the_least_are_left() {
    check(|t| {
        let bounds = bounds(t);
        let (limit, more, drop, step) = (size(t, 80), t.usize_range(0, 64), *t.choose(&DROPS), size(t, 130));
        let (low, high) = fit::drop_cut(&bounds, limit, more, drop, step);
        let last = bounds.len() - 1;
        assert!(low <= high && high <= last && high - low >= least(drop, last));
        assert!(if drop == Drop::End { low == 0 } else { high == last });
        assert!(bounds[high] - bounds[low] + more <= limit || high - low == least(drop, last));
        // The kept items are shown uncut, unless there are only the least of them.
        let content = vec![7; bounds[last]];
        let room = fit::room(&content, content.len(), None, Some(limit), false);
        if room.over().is_some() {
            let (shown, a, b) = room.drop(&bounds, &bounds, more, drop, step);
            assert!(
                shown.shown_tokens() == bounds[b] - bounds[a] || (b - a == least(drop, last) && drop != Drop::Children)
            );
        }
    });
}

/// Items leave one at a time from the drop side, and only while the rest does not fit.
#[test]
fn with_no_step_no_item_is_dropped_that_would_have_fit() {
    check(|t| {
        let bounds = bounds(t);
        let (limit, more, drop) = (size(t, 80), t.usize_range(0, 64), *t.choose(&DROPS));
        let (mut low, mut high) = (0, bounds.len() - 1);
        while high - low > least(drop, bounds.len() - 1) && bounds[high] - bounds[low] + more > limit {
            match drop {
                Drop::End => high -= 1,
                _ => low += 1,
            }
        }
        assert_eq!(fit::drop_cut(&bounds, limit, more, drop, 0), (low, high));
    });
}

/// An item the box shows stays when there is more room, and when items are added far from it.
#[test]
fn more_room_never_drops_an_item_and_a_cut_only_moves_forward_as_items_are_added() {
    check(|t| {
        let all = bounds(t);
        let (limit, more, drop, step) = (
            size(t, 80),
            t.usize_range(0, 64),
            *t.choose(&DROPS),
            t.usize_range(0, 130),
        );
        let wider = limit.saturating_add(t.usize_range(0, 40));
        let (tight, wide) = (
            fit::drop_cut(&all, limit, more, drop, step),
            fit::drop_cut(&all, wider, more, drop, step),
        );
        assert!(wide.0 <= tight.0 && wide.1 >= tight.1, "{tight:?} then {wide:?}");
        // What was added last, for a box that drops its start; first, for one that drops its end.
        let k = t.pick(all.len());
        if drop == Drop::End {
            let fewer: Vec<usize> = all[k..].iter().map(|b| b - all[k]).collect();
            let (before, now) = (
                fit::drop_cut(&fewer, limit, more, drop, step).1,
                fit::drop_cut(&all, limit, more, drop, step).1,
            );
            assert!(all[all.len() - 1] - all[now] >= fewer[fewer.len() - 1] - fewer[before]);
        } else {
            let before = fit::drop_cut(&all[..=k], limit, more, drop, step).0;
            assert!(fit::drop_cut(&all, limit, more, drop, step).0 >= before);
        }
    });
}

/// With a step, the cut is the first boundary at or past the least multiple of the step that is
/// enough, so it moves once a step and not once an item.
#[test]
fn a_stepped_cut_is_the_first_boundary_past_a_multiple_of_the_step() {
    check(|t| {
        let bounds = bounds(t);
        let (limit, more, drop, step) = (
            size(t, 80),
            t.usize_range(0, 64),
            *t.choose(&DROPS),
            t.usize_range(1, 130),
        );
        let (low, high) = fit::drop_cut(&bounds, limit, more, drop, step);
        let (last, n) = (bounds.len() - 1, bounds[bounds.len() - 1]);
        let need = (n + more).saturating_sub(limit).div_ceil(step) * step;
        if drop == Drop::End {
            assert!(high == last || n - bounds[high + 1] < need);
            assert!(n - bounds[high] >= need || high == least(drop, last));
        } else {
            assert!(low == 0 || bounds[low - 1] < need);
            assert!(bounds[low] >= need || low == last - least(drop, last));
        }
    });
}

const APP: &str = r#"
export default function Main({items, limit, window, overflow, step, more, inner}) {
  const style = {'max-tokens': limit, overflow};
  if (step !== null) style['drop-step'] = step;
  if (more !== null) style.more = more;
  return <box style={style}>{items.map(x =>
    inner === null ? <text>{x}</text> : <box style={{'max-tokens': inner, overflow: 'clip-end'}}>{x}</box>)}</box>;
}"#;

/// The same through an app: whatever is in a box, the box within a box, and its marker, no more
/// tokens are laid out than its limit, and content under it is laid out whole.
#[test]
fn an_apps_box_lays_out_at_most_its_limit_and_all_that_fits() {
    let dir = std::env::temp_dir().join(format!("aff-prop-fit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.tsx");
    std::fs::write(&app, APP).unwrap();
    let enc = tokenizer::encoder();
    let view = View::load(&app, "Main", &enc).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let policies = [
        "clip-end",
        "clip-start",
        "clip-middle",
        "elide",
        "drop-start",
        "drop-end",
        "drop-children",
    ];
    check(|t| {
        let items = t.vec_of(6, |t| t.utf8_string(8));
        let limit = t.usize_range(0, 40);
        let state = json!({
            "items": items,
            "limit": limit,
            "overflow": t.choose(&policies),
            "step": t.one_in(3).then(|| t.usize_range(0, 40)),
            "more": t.bool().then(|| *t.choose(&["…", "[{hidden} of {total} hidden]\n", "", "é{id}"])),
            "inner": t.one_in(3).then(|| t.usize_range(0, 9)),
        });
        let render = |state: &serde_json::Value| {
            let now = "2026-10-23T00:00:00".parse().unwrap();
            let state = affordance::value::state(state);
            view.render(&enc, state, &mut RunCache::new(false), now).unwrap()
        };
        let laid = render(&state);
        assert!(
            laid.ids.len() <= limit,
            "{} tokens in a box of {limit}: {state}",
            laid.ids.len()
        );
        assert!(laid.spans.iter().all(|s| s.start <= s.end && s.end <= laid.ids.len()));
        let mut wide = state.clone();
        wide["limit"] = json!(1_000_000);
        let whole = render(&wide);
        if whole.ids.len() <= limit {
            assert_eq!(laid.ids, whole.ids, "{state}");
        }
    });
}
