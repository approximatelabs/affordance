//! Property tests: a property is a function of generated values, and [`check`] looks for values it
//! fails on.
//!
//! A generator takes its choices from a [`Tape`] of bytes, so every generated value, however
//! nested, is written down by the bytes that were read to make it. A failure is made small by
//! making its tape small (fewer bytes, then lower ones: every draw reads a zero as its simplest
//! value), and the same tape makes the same values again:
//!
//! ```text
//! AFFORDANCE_PROP_SEED=tape:07ff cargo test --profile ci --test suite prop_fit::a_box   that case alone
//! AFFORDANCE_PROP_SEED=41 cargo test ..                                               the tape of seed 41
//! AFFORDANCE_PROP_RUNS=5000 cargo test ..                                             5,000 tapes, not 96
//! AFFORDANCE_PROP_SHRINK_STEPS=20000 cargo test ..                                    look longer for a small case
//! ```
//!
//! The seeds are the same on every run (0, 1, 2, ..): a test that passes keeps passing until the
//! code changes. The first tape is all zeros.
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

/// How many tapes a property is tried on.
const RUNS: u64 = 96;
/// How many smaller tapes are tried once one fails.
const SHRINK_STEPS: usize = 2000;
/// A tape is zeros past this many bytes, so that every generator ends.
const LONGEST: usize = 1 << 16;

/// The SplitMix64 generator.
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// The choices a generator makes, in order. Each draw reads bytes; those already written are read
/// first, and past them new ones are drawn (or zeros, when a tape is replayed).
pub struct Tape {
    bytes: Vec<u8>,
    at: usize,
    random: Option<SplitMix64>,
    /// One draw in eight is the end of its range or next to it.
    edges: bool,
}

/// What `assume` leaves a property with: the values are not ones it speaks of.
struct Rejected;

impl Tape {
    /// The tape of these bytes, then zeros.
    pub fn replay(bytes: &[u8]) -> Tape {
        Tape {
            bytes: bytes.to_vec(),
            at: 0,
            random: None,
            edges: false,
        }
    }

    /// The tape of a seed. One seed in two draws the ends of ranges often.
    pub fn seeded(seed: u64) -> Tape {
        Tape {
            random: Some(SplitMix64(seed)),
            edges: seed % 2 == 1,
            ..Tape::replay(&[])
        }
    }

    /// The bytes read so far.
    fn used(mut self) -> Vec<u8> {
        self.bytes.truncate(self.at);
        self.bytes
    }

    /// A number of `size` bytes, the highest first: a lower tape is a lower number.
    fn word(&mut self, size: usize) -> u64 {
        if self.at >= self.bytes.len() {
            let mut drawn = 0;
            if let Some(random) = self.random.as_mut().filter(|_| self.at < LONGEST) {
                drawn = random.next();
                if self.edges && random.next().is_multiple_of(8) {
                    let top = u64::MAX >> (64 - 8 * size);
                    drawn = [0, 1, top / 2, top / 2 + 1, top - 1, top][(drawn % 6) as usize];
                }
            }
            self.bytes.extend_from_slice(&drawn.to_be_bytes()[8 - size..]);
        }
        // (A tape cut inside a number goes on in zeros.)
        self.bytes.resize(self.bytes.len().max(self.at + size), 0);
        let word = &self.bytes[self.at..self.at + size];
        self.at += size;
        word.iter().fold(0, |number, byte| number << 8 | u64::from(*byte))
    }

    pub fn u8(&mut self) -> u8 {
        self.word(1) as u8
    }

    pub fn u16(&mut self) -> u16 {
        self.word(2) as u16
    }

    pub fn u32(&mut self) -> u32 {
        self.word(4) as u32
    }

    pub fn u64(&mut self) -> u64 {
        self.word(8)
    }

    /// A number from `low` to `high`, both included.
    pub fn usize_range(&mut self, low: usize, high: usize) -> usize {
        assert!(low <= high, "no number from {low} to {high}");
        let count = (high - low) as u128 + 1;
        let size = match count - 1 {
            0..=0xff => 1,
            0x100..=0xffff => 2,
            _ => 8,
        };
        // The share of the range the word is of its own: a lower word is a lower number.
        low + ((u128::from(self.word(size)) * count) >> (8 * size)) as usize
    }

    /// A number under `count`.
    pub fn pick(&mut self, count: usize) -> usize {
        assert!(count > 0, "nothing to pick from");
        self.usize_range(0, count - 1)
    }

    /// False, as a zero is, for the lower half.
    pub fn bool(&mut self) -> bool {
        self.pick(2) == 1
    }

    /// True once in `count` times or so; false as a zero is.
    pub fn one_in(&mut self, count: usize) -> bool {
        self.pick(count) == count - 1
    }

    /// One of `options`; the first is the simplest.
    pub fn choose<'a, T>(&mut self, options: &'a [T]) -> &'a T {
        &options[self.pick(options.len())]
    }

    /// A length up to `most`: mostly short, now and then the longest.
    pub fn len_biased(&mut self, most: usize) -> usize {
        match self.u8() {
            240.. => most,
            under => self.usize_range(0, most.min(usize::from(under) / 8)),
        }
    }

    /// Up to `most` items. Each is written after a byte that says there is one more, so a smaller
    /// tape leaves out any of them.
    pub fn vec_of<T>(&mut self, most: usize, mut item: impl FnMut(&mut Tape) -> T) -> Vec<T> {
        let mean = (most / 2).clamp(1, 100);
        let mut items = vec![];
        while items.len() < most && usize::from(self.u8()) * (mean + 1) >= 256 {
            items.push(item(self));
        }
        items
    }

    pub fn bytes(&mut self, most: usize) -> Vec<u8> {
        self.vec_of(most, Tape::u8)
    }

    /// Text of up to `most` printable ASCII characters.
    pub fn ascii_string(&mut self, most: usize) -> String {
        self.vec_of(most, |t| *t.choose(ASCII) as char).into_iter().collect()
    }

    /// Text of up to `most` characters of one to four bytes, with those that text handling gets
    /// wrong: combining marks, joiners, controls, private-use characters, the ends of the planes.
    pub fn utf8_string(&mut self, most: usize) -> String {
        self.vec_of(most, |t| match t.pick(8) {
            0..=3 => *t.choose(ASCII) as char,
            4..=6 => *t.choose(&ODD),
            _ => char::from_u32(t.usize_range(0, 0x10_ffff) as u32).unwrap_or('\u{fffd}'),
        })
        .into_iter()
        .collect()
    }

    /// Goes on only when the values drawn are ones the property speaks of.
    pub fn assume(&mut self, holds: bool) {
        if !holds {
            resume_unwind(Box::new(Rejected));
        }
    }
}

const ASCII: &[u8] = b"abcxyzABCXYZ0123456789 _-.,:;!?/\\|'\"`()[]{}<>=+*&%$#@~^";
const ODD: [char; 24] = [
    'é',
    'ß',
    '\u{301}',
    '\u{a0}',
    '日',
    '本',
    '…',
    '\u{ff5c}',
    '\u{2581}',
    '\u{200d}',
    '\u{feff}',
    '\u{fffc}',
    '\u{fffd}',
    '\u{2028}',
    '\u{e010}',
    '👍',
    '\u{1f3fd}',
    '\u{10ffff}',
    '\0',
    '\n',
    '\r',
    '\t',
    '\u{1b}',
    '\u{7f}',
];

/// Where a run starts and how long it looks, from the environment.
struct Plan {
    seeds: std::ops::Range<u64>,
    zeros: bool,
    steps: usize,
}

/// A failure, made small.
struct Failure {
    seed: Option<u64>,
    /// How long the tape was that failed first.
    from: usize,
    tape: Vec<u8>,
    probes: usize,
    cause: String,
}

/// Tries `property` on many tapes, and fails with the smallest tape found that it fails on.
pub fn check<F: Fn(&mut Tape)>(property: F) {
    let name = std::any::type_name::<F>().trim_end_matches("::{{closure}}");
    let name = name.split_once("::").map_or(name, |(_, path)| path);
    let number = |key: &str| {
        let text = std::env::var(key).ok()?;
        Some(whole(&text).unwrap_or_else(|| panic!("{key}={text}: not a whole number")))
    };
    let runs = number("AFFORDANCE_PROP_RUNS");
    let steps = number("AFFORDANCE_PROP_SHRINK_STEPS").map_or(SHRINK_STEPS, |n| n as usize);
    let plan = match std::env::var("AFFORDANCE_PROP_SEED") {
        Ok(seed) => {
            if let Some(hex) = seed.strip_prefix("tape:") {
                let tape = from_hex(hex).unwrap_or_else(|| panic!("AFFORDANCE_PROP_SEED={seed}: not a tape"));
                // Not caught: the failure is shown as the property's own, with its backtrace.
                return property(&mut Tape::replay(&tape));
            }
            let first = whole(&seed).unwrap_or_else(|| panic!("AFFORDANCE_PROP_SEED={seed}: not a seed or a tape"));
            Plan {
                seeds: first..first.saturating_add(runs.unwrap_or(1)),
                zeros: false,
                steps,
            }
        }
        Err(_) => Plan {
            seeds: 0..runs.unwrap_or(RUNS),
            zeros: true,
            steps,
        },
    };
    if let Some(f) = search(&plan, &property) {
        let seed = f.seed.map_or("the tape of zeros".into(), |s| format!("seed {s}"));
        panic!(
            "property `{name}` failed ({seed}, {} bytes made {} in {} steps)\n\
             replay: AFFORDANCE_PROP_SEED=tape:{} cargo test --profile ci --test suite {name}\n\
             cause: {}",
            f.from,
            f.tape.len(),
            f.probes,
            to_hex(&f.tape),
            f.cause
        );
    }
}

/// The first failure of `property` among the plan's tapes, made small.
fn search(plan: &Plan, property: &dyn Fn(&mut Tape)) -> Option<Failure> {
    let zeros = plan.zeros.then_some(None);
    let (mut tried, mut rejected) = (0u64, 0u64);
    for seed in zeros.into_iter().chain(plan.seeds.clone().map(Some)) {
        let tape = seed.map_or_else(|| Tape::replay(&[]), Tape::seeded);
        tried += 1;
        match outcome(tape, property) {
            Outcome::Held => {}
            Outcome::Rejected => rejected += 1,
            Outcome::Failed(tape, cause) => {
                let from = tape.len();
                let (tape, cause, probes) = shrink(tape, cause, plan.steps, property);
                return Some(Failure {
                    seed,
                    from,
                    tape,
                    probes,
                    cause,
                });
            }
        }
    }
    assert!(
        tried < 20 || rejected * 10 <= tried * 9,
        "{rejected} of {tried} tapes made values the property does not speak of (`assume`)"
    );
    None
}

enum Outcome {
    Held,
    Rejected,
    /// The bytes it read, and what it said.
    Failed(Vec<u8>, String),
}

thread_local! {
    /// A property is being tried on this thread: its panics are kept here, not printed.
    static TRYING: Cell<bool> = const { Cell::new(false) };
    static SAID: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn outcome(mut tape: Tape, property: &dyn Fn(&mut Tape)) -> Outcome {
    static QUIET: std::sync::Once = std::sync::Once::new();
    QUIET.call_once(|| {
        let shown = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| match TRYING.get() {
            true => SAID.set(Some(info.to_string())),
            false => shown(info),
        }));
    });
    let before = TRYING.replace(true);
    // (A panic that an earlier property caught itself was said here too.)
    SAID.set(None);
    let result = catch_unwind(AssertUnwindSafe(|| property(&mut tape)));
    TRYING.set(before);
    match result {
        Ok(()) => Outcome::Held,
        Err(payload) if payload.is::<Rejected>() => Outcome::Rejected,
        Err(payload) => Outcome::Failed(tape.used(), SAID.take().unwrap_or_else(|| said(&*payload))),
    }
}

/// The message of a panic that ran no hook (one resumed from another thread).
fn said(payload: &(dyn Any + Send)) -> String {
    let text = payload.downcast_ref::<String>().map(String::as_str);
    text.or(payload.downcast_ref::<&str>().copied())
        .unwrap_or("a panic with no message")
        .to_string()
}

/// Whether tape `a` is smaller than `b`: shorter, or as long and lower at the first difference.
fn smaller(a: &[u8], b: &[u8]) -> bool {
    (a.len(), a) < (b.len(), b)
}

/// A smaller tape the property still fails on, with what it said and how many were tried: four
/// passes, again until none of them finds a smaller one.
fn shrink(tape: Vec<u8>, cause: String, steps: usize, property: &dyn Fn(&mut Tape)) -> (Vec<u8>, String, usize) {
    let (mut best, mut cause, mut probes) = (tape, cause, 0);
    // Keeps `next` if it is smaller and fails.
    let mut take = |best: &mut Vec<u8>, next: Vec<u8>| -> bool {
        if probes >= steps || !smaller(&next, best) {
            return false;
        }
        probes += 1;
        match outcome(Tape::replay(&next), property) {
            Outcome::Failed(used, said) if smaller(&used, best) => {
                (*best, cause) = (used, said);
                true
            }
            _ => false,
        }
    };
    loop {
        let before = best.clone();
        // 1. Leave out runs of bytes: halves, quarters, .. single bytes.
        let mut size = best.len().div_ceil(2);
        while size > 0 {
            let mut at = 0;
            while at < best.len() {
                let end = (at + size).min(best.len());
                let next = [&best[..at], &best[end..]].concat();
                if !take(&mut best, next) {
                    at += size;
                }
            }
            size /= 2;
        }
        // 2. Lower each byte: to zero, or to the lowest a binary search finds.
        for at in 0.. {
            let Some(&byte) = best.get(at) else { break };
            let (mut low, mut high, mut middle) = (0, byte, 0);
            while low < high {
                let mut next = best.clone();
                next[at] = middle;
                if !take(&mut best, next) {
                    low = middle + 1;
                } else if best.get(at) == Some(&middle) {
                    high = middle;
                } else {
                    break;
                }
                middle = low + (high - low) / 2;
            }
        }
        // 3. Put the lower of two neighbours first.
        for at in 1.. {
            if at >= best.len() {
                break;
            }
            let mut next = best.clone();
            next.swap(at - 1, at);
            take(&mut best, next);
        }
        // 4. Take one from a byte, or from the number it is the higher part of (0x0100 to 0x00ff).
        for at in 0.. {
            if at >= best.len() {
                break;
            }
            while best.get(at).is_some_and(|byte| *byte > 0) {
                let mut next = best.clone();
                next[at] -= 1;
                if take(&mut best, next.clone()) {
                    continue;
                }
                // (With no lower part, or one that is 255, that was the same tape.)
                match next.get_mut(at + 1) {
                    Some(low) if *low < 255 => *low = 255,
                    _ => break,
                }
                if !take(&mut best, next) {
                    break;
                }
            }
        }
        if best == before {
            break;
        }
    }
    (best, cause, probes)
}

/// A whole number, in decimal or as `0x..`.
fn whole(text: &str) -> Option<u64> {
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

/// A tape as it is printed: the zeros at its end left out, since a replay goes on in zeros.
fn to_hex(tape: &[u8]) -> String {
    let len = tape.iter().rposition(|b| *b != 0).map_or(0, |last| last + 1);
    tape[..len].iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let pairs = text.as_bytes().chunks(2);
    pairs
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok().filter(|p| p.len() == 2)?, 16).ok())
        .collect()
}

/// The tape's own tests, for a test program to run: this crate is a helper that builds none.
#[doc(hidden)]
pub fn run_self_tests() {
    self_tests::a_failure_is_made_as_small_as_it_can_be();
    self_tests::a_failures_tape_makes_the_same_values_again();
    self_tests::a_failure_says_what_its_own_panic_said();
    self_tests::a_draw_of_zeros_is_the_simplest_value_and_every_draw_is_in_its_range();
    self_tests::values_a_property_does_not_speak_of_are_passed_over();
    self_tests::a_search_for_a_smaller_tape_ends_after_its_steps();
}

mod self_tests {
    use super::*;

    fn plan(runs: u64) -> Plan {
        Plan {
            seeds: 0..runs,
            zeros: true,
            steps: SHRINK_STEPS,
        }
    }

    /// What `draw` makes of the smallest tape found on which `holds` is false of it.
    fn smallest<T>(draw: impl Fn(&mut Tape) -> T, holds: impl Fn(&T) -> bool) -> T {
        let failure = search(&plan(500), &|t| assert!(holds(&draw(t)))).expect("a value it fails on");
        draw(&mut Tape::replay(&failure.tape))
    }

    pub fn a_failure_is_made_as_small_as_it_can_be() {
        assert_eq!(smallest(Tape::u32, |n| *n < 1000), 1000);
        assert_eq!(smallest(Tape::u16, |n| *n < 256), 256);
        assert_eq!(smallest(|t| t.usize_range(5, 5000), |n| *n < 77), 77);
        assert_eq!(smallest(|t| t.vec_of(20, Tape::u8), |v| v.len() < 3), [0, 0, 0]);
        // One item of many matters: the others go, and it is the least that fails.
        let items = |t: &mut Tape| t.vec_of(20, |t| t.usize_range(0, 200));
        assert_eq!(smallest(items, |v| v.iter().all(|n| *n < 150)), [150]);
        // Two that depend on each other: neither can be lowered alone below what the other leaves.
        let two = smallest(items, |v| v.iter().sum::<usize>() < 300);
        assert_eq!((two.len(), two.iter().sum::<usize>()), (2, 300), "{two:?}");
        // An order that fails is put as low as it goes.
        assert_eq!(smallest(items, |v| v.is_sorted()), [1, 0]);
        assert_eq!(smallest(|t| t.utf8_string(12), |s| s.is_ascii()), "é");
    }

    pub fn a_failures_tape_makes_the_same_values_again() {
        let draw = |t: &mut Tape| {
            (
                t.utf8_string(9),
                t.vec_of(9, Tape::u64),
                t.ascii_string(9),
                t.bytes(9),
                t.bool(),
            )
        };
        let fails = |t: &mut Tape| assert!(draw(t).1.iter().all(|n| n % 7 != 3), "seven");
        let failure = search(&plan(500), &fails).unwrap();
        assert!(
            failure.tape.len() <= failure.from && failure.cause.contains("seven"),
            "{}",
            failure.cause
        );
        // What is printed is read back as the tape, and the tape fails as it did, however often.
        let read = from_hex(&to_hex(&failure.tape)).unwrap();
        assert!(failure.tape.starts_with(&read));
        let first = draw(&mut Tape::replay(&read));
        for _ in 0..3 {
            assert_eq!(draw(&mut Tape::replay(&read)), first);
            let Outcome::Failed(used, cause) = outcome(Tape::replay(&read), &fails) else {
                panic!("the tape no longer fails")
            };
            assert_eq!((&used, &cause), (&failure.tape, &failure.cause));
        }
        // And a search finds the same failure again.
        assert_eq!(search(&plan(500), &fails).unwrap().tape, failure.tape);
        assert_eq!(
            (from_hex("0"), from_hex("zz"), whole("0x1f"), whole("-1")),
            (None, None, Some(31), None)
        );
    }

    /// A panic that a property caught itself is not what a later one failed with.
    pub fn a_failure_says_what_its_own_panic_said() {
        let fails = |t: &mut Tape| match t.u8() {
            // (The hook hears this one, and not the one that is resumed.)
            0 => drop(catch_unwind(|| panic!("caught"))),
            _ => resume_unwind(Box::new("its own")),
        };
        assert!(matches!(outcome(Tape::replay(&[0]), &fails), Outcome::Held));
        let Outcome::Failed(tape, cause) = outcome(Tape::replay(&[1]), &fails) else {
            panic!("it does not fail")
        };
        assert_eq!((tape.as_slice(), cause.as_str()), ([1].as_slice(), "its own"));
    }

    pub fn a_draw_of_zeros_is_the_simplest_value_and_every_draw_is_in_its_range() {
        let mut zeros = Tape::replay(&[]);
        assert_eq!(
            (zeros.u64(), zeros.bool(), zeros.one_in(1), zeros.len_biased(9)),
            (0, false, true, 0)
        );
        assert_eq!(
            (zeros.utf8_string(9), zeros.usize_range(3, usize::MAX)),
            (String::new(), 3)
        );
        let (mut longest, mut top, mut whole_range) = (0, 0, false);
        for seed in 0..400 {
            let mut t = Tape::seeded(seed);
            assert!((3..=9).contains(&t.usize_range(3, 9)));
            top = top.max(t.usize_range(0, usize::MAX));
            whole_range |= t.usize_range(0, usize::MAX) == 0;
            let (len, items) = (t.len_biased(40), t.vec_of(40, Tape::u8));
            assert!(len <= 40 && items.len() <= 40);
            longest = longest.max(len);
            assert!(t.ascii_string(30).is_ascii() && t.utf8_string(30).chars().count() <= 30);
        }
        assert_eq!((longest, top, whole_range), (40, usize::MAX, true));
        // A generator that never stops drawing gets zeros in the end.
        let mut t = Tape::seeded(1);
        while t.u8() != 0 || t.u64() != 0 {}
    }

    pub fn values_a_property_does_not_speak_of_are_passed_over() {
        let even = |t: &mut Tape| {
            let n = t.u32();
            t.assume(n.is_multiple_of(2));
            assert!(n.is_multiple_of(2) && n < 5000);
        };
        let failure = search(&plan(100), &even).unwrap();
        // (A smaller tape that makes an odd number is no failure, so none is reported.)
        let n = Tape::replay(&failure.tape).u32();
        assert!(n.is_multiple_of(2) && (5000..=5120).contains(&n), "{n}");
        let none = catch_unwind(|| search(&plan(100), &|t| t.assume(false)));
        assert!(said(&*none.err().unwrap()).starts_with("101 of 101 tapes"));
    }

    pub fn a_search_for_a_smaller_tape_ends_after_its_steps() {
        let tried = Cell::new(0);
        let fails = |t: &mut Tape| {
            tried.set(tried.get() + 1);
            assert!(t.vec_of(200, Tape::u64).len() < 40);
        };
        let few = Plan { steps: 7, ..plan(500) };
        let failure = search(&few, &fails).unwrap();
        assert_eq!(failure.probes, 7);
        assert_eq!(tried.get(), failure.seed.unwrap() + 2 + 7);
    }
}
