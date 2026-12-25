//! What a tokenizer costs: the time to load it, the memory it holds once loaded and at most while
//! loading, and how fast one thread encodes text with it and decodes the ids.
//!
//!     cargo run --release -p affordance-tools --bin tokenizer_bench -- [--text FILE] ref/tokenizers/Qwen__Qwen3-8B.json ...
//!     cargo run --release -p affordance-tools --bin tokenizer_bench -- --threads 1,8,64 ref/tokenizers/Qwen__Qwen3-8B.json
//!
//! Without `--text` the text is the repository's guides, specifications and engine source, and a
//! paragraph in each of twelve languages, about 2 MB in all. Each number is the best of several
//! passes. With `--threads` the same file is loaded on that many threads at once: loading that
//! scales is N loads in the time of one.
use affordance::emit::Encoder;
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Counts the bytes the program takes while `COUNTS` is set, and the most it held.
struct Counting;

static COUNTS: AtomicBool = AtomicBool::new(false);
static LIVE: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicIsize = AtomicIsize::new(0);

fn changed(by: isize) {
    if COUNTS.load(Relaxed) {
        PEAK.fetch_max(LIVE.fetch_add(by, Relaxed) + by, Relaxed);
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        changed(layout.size() as isize);
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        changed(layout.size() as isize);
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        changed(-(layout.size() as isize));
        unsafe { System.dealloc(at, layout) }
    }
    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        changed(size as isize - layout.size() as isize);
        unsafe { System.realloc(at, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const PASSES: usize = 7;

/// The same thing said in twelve languages.
const LANGUAGES: &str = "The tide tables for the harbour are printed every spring, and the ferry keeps to them.
Die Gezeitentafeln für den Hafen erscheinen jedes Frühjahr, und die Fähre hält sich daran.
Les tables des marées du port sont imprimées chaque printemps, et le ferry s'y tient.
Las tablas de mareas del puerto se imprimen cada primavera, y el transbordador las respeta.
Таблицы приливов для гавани печатают каждую весну, и паром ходит по ним.
Οι πίνακες της παλίρροιας για το λιμάνι τυπώνονται κάθε άνοιξη, και το πλοίο τους ακολουθεί.
تُطبع جداول المد والجزر للميناء كل ربيع، وتلتزم بها العبّارة.
לוחות הגאות של הנמל מודפסים בכל אביב, והמעבורת נצמדת אליהם.
बंदरगाह की ज्वार सारणी हर वसंत में छपती है, और नौका उसी के अनुसार चलती है।
港口的潮汐表每年春天印制，渡轮按表开行，2026年共有1,204个班次。
港の潮汐表は毎年春に印刷され、フェリーはそれに従って運航します。
항구의 조석표는 매년 봄에 인쇄되며, 여객선은 그 표에 따라 운항합니다.
";

/// The files under `dir` with extension `ext`, in the order of their names.
fn files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    all.sort();
    for p in all {
        if p.is_dir() {
            files(&p, ext, out);
        } else if p.extension().is_some_and(|e| e == ext) {
            out.push(p);
        }
    }
}

fn mixed_text() -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut some = vec![];
    files(&root.join("docs"), "md", &mut some);
    files(&root.join("spec"), "md", &mut some);
    files(&root.join("crates/vm/src"), "rs", &mut some);
    let mut text = String::new();
    for p in some {
        text.push_str(&std::fs::read_to_string(p).unwrap());
        text.push_str(LANGUAGES);
        if text.len() > 2_000_000 {
            break;
        }
    }
    text
}

fn best(mut f: impl FnMut()) -> Duration {
    let times = (0..PASSES).map(|_| {
        let t = Instant::now();
        f();
        t.elapsed()
    });
    times.min().unwrap()
}

/// The same file loaded on `n` threads at once.
fn together(n: usize, path: &str) -> Duration {
    best(|| {
        std::thread::scope(|s| {
            for _ in 0..n {
                s.spawn(|| drop(Encoder::from_file(path).unwrap()));
            }
        })
    })
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut option = |name: &str| {
        let given = args.first().is_some_and(|a| a == name);
        given.then(|| args.drain(..2).nth(1).unwrap())
    };
    let threads = option("--threads");
    let text = match option("--text") {
        Some(path) => std::fs::read_to_string(path).unwrap(),
        None => mixed_text(),
    };
    for path in args {
        let name = Path::new(&path).file_name().unwrap().to_str().unwrap();
        let ms = |t: Duration| t.as_secs_f64() * 1e3;
        if let Some(threads) = &threads {
            for n in threads.split(',').map(|n| n.parse().unwrap()) {
                println!("{name:<48} {n:>3} loads at once: {:>7.1} ms", ms(together(n, &path)));
            }
            continue;
        }
        let load = best(|| drop(Encoder::from_file(&path).unwrap()));
        COUNTS.store(true, Relaxed);
        LIVE.store(0, Relaxed);
        PEAK.store(0, Relaxed);
        let enc = Encoder::from_file(&path).unwrap();
        COUNTS.store(false, Relaxed);
        let (holds, peak) = (LIVE.load(Relaxed), PEAK.load(Relaxed));
        let mut ids = vec![];
        let plain = best(|| ids = black_box(enc.encode_run(&text, true, false)));
        let safe = best(|| drop(black_box(enc.encode_run(&text, true, true))));
        let count = best(|| {
            black_box(enc.count_run(&text));
        });
        let decode = best(|| drop(black_box(enc.decode(&ids).unwrap())));
        let mb = |t: Duration| text.len() as f64 / 1e6 / t.as_secs_f64();
        println!(
            "{name:<48} load {:>6.1} ms, holds {:>6.1} MB, peak {:>6.1} MB   {:.2} MB of text, {} ids: {:>6.1} MB/s, safe {:>6.1} MB/s, count {:>6.1} MB/s, decode {:>6.1} MB/s",
            ms(load),
            holds as f64 / 1e6,
            peak as f64 / 1e6,
            text.len() as f64 / 1e6,
            ids.len(),
            mb(plain),
            mb(safe),
            mb(count),
            mb(decode),
        );
    }
}
