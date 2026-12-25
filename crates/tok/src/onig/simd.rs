//! The class lookup with the instructions of x86-64 processors that have AVX2: the only code of this
//! crate that is not safe Rust. An [`Avx2`] is made only where the processor has the instructions, so
//! whoever holds one may call what is compiled for them.

use super::MatchError;
use super::class::{Class, Probe, Wide};
use super::prog::{Blank, Lane, Prog};
use super::vm::{Place, Scratch};
use std::arch::x86_64::*;

/// Proof that the processor has AVX2, BMI1 and BMI2. Only [`Avx2::detect`] makes one.
#[derive(Clone, Copy, Debug)]
pub struct Avx2(());

impl Avx2 {
    pub fn detect() -> Option<Avx2> {
        let has =
            is_x86_feature_detected!("avx2") && is_x86_feature_detected!("bmi1") && is_x86_feature_detected!("bmi2");
        has.then_some(Avx2(()))
    }

    /// [`Prog::next`], all of it compiled for these processors.
    pub fn next(
        self,
        prog: &Prog,
        s: &mut Scratch,
        text: &str,
        place: &mut Place,
    ) -> Result<Option<(usize, usize)>, MatchError> {
        // SAFETY: `self` is proof of the instructions.
        unsafe { next(self, prog, s, text, place) }
    }

    /// [`Prog::cut`], all of it compiled for these processors.
    pub fn cut(
        self,
        prog: &Prog,
        s: &mut Scratch,
        text: &str,
        place: &mut Place,
        gap: u32,
        ends: &mut [u32],
    ) -> Result<usize, MatchError> {
        // SAFETY: `self` is proof of the instructions.
        unsafe { cut(self, prog, s, text, place, gap, ends) }
    }
}

/// 16 bytes at a time.
impl Probe for Avx2 {
    const WIDTH: usize = 16;
    const MANY: bool = true;
    type Chunk = [u8; 16];

    #[inline(always)]
    fn chunk(self, text: &[u8]) -> Option<&[u8; 16]> {
        text.first_chunk()
    }

    #[inline(always)]
    fn probe(self, class: &Class, chunk: &[u8; 16]) -> u32 {
        // SAFETY: `self` is proof of the instructions.
        unsafe { members(class, chunk) }
    }

    #[inline(always)]
    fn probe_many(self, class: &Class, text: &[u8; 64]) -> u64 {
        // SAFETY: `self` is proof of the instructions.
        unsafe { members_many(class, text) }
    }

    #[inline(always)]
    fn search(
        self,
        prog: &Prog,
        s: &mut Scratch,
        text: &str,
        place: &mut Place,
    ) -> Result<Option<(usize, usize)>, MatchError> {
        // SAFETY: `self` is proof of the instructions.
        unsafe { search(self, prog, s, text, place) }
    }

    #[inline(always)]
    fn glide_on(self, prog: &Prog, lane: &Lane, text: &[u8], p: usize) -> usize {
        // SAFETY: `self` is proof of the instructions.
        unsafe { glide_on(self, prog, lane, text, p) }
    }

    #[inline(always)]
    fn blank_on(self, prog: &Prog, blank: &Blank, text: &[u8], p: usize) -> usize {
        // SAFETY: `self` is proof of the instructions.
        unsafe { blank_on(self, prog, blank, text, p) }
    }
}

#[target_feature(enable = "avx2,bmi1,bmi2")]
fn next(
    avx2: Avx2,
    prog: &Prog,
    s: &mut Scratch,
    text: &str,
    place: &mut Place,
) -> Result<Option<(usize, usize)>, MatchError> {
    prog.next(avx2, s, text, place)
}

#[target_feature(enable = "avx2,bmi1,bmi2")]
fn cut(
    avx2: Avx2,
    prog: &Prog,
    s: &mut Scratch,
    text: &str,
    place: &mut Place,
    gap: u32,
    ends: &mut [u32],
) -> Result<usize, MatchError> {
    prog.cut(avx2, s, text, place, gap, ends)
}

#[target_feature(enable = "avx2,bmi1,bmi2")]
fn search(
    avx2: Avx2,
    prog: &Prog,
    s: &mut Scratch,
    text: &str,
    place: &mut Place,
) -> Result<Option<(usize, usize)>, MatchError> {
    prog.search(avx2, s, text, place)
}

#[target_feature(enable = "avx2,bmi1,bmi2")]
fn glide_on(avx2: Avx2, prog: &Prog, lane: &Lane, text: &[u8], p: usize) -> usize {
    prog.glide_on(avx2, lane, text, p)
}

#[target_feature(enable = "avx2,bmi1,bmi2")]
fn blank_on(avx2: Avx2, prog: &Prog, blank: &Blank, text: &[u8], p: usize) -> usize {
    prog.blank_on(avx2, blank, text, p)
}

#[inline]
#[target_feature(enable = "avx2")]
fn load(bytes: &[u8; 16]) -> __m128i {
    // SAFETY: there are 16 bytes to read, and they need no alignment.
    unsafe { _mm_loadu_si128(bytes.as_ptr().cast()) }
}

#[inline]
#[target_feature(enable = "avx2")]
fn load_wide(bytes: &[u8; 32]) -> __m256i {
    // SAFETY: there are 32 bytes to read, and they need no alignment.
    unsafe { _mm256_loadu_si256(bytes.as_ptr().cast()) }
}

/// Bit `h` in byte `h`: what a class's table is asked for in row `h`.
const ROWS: [u8; 16] = [1, 2, 4, 8, 16, 32, 64, 128, 0, 0, 0, 0, 0, 0, 0, 0];

#[inline]
#[target_feature(enable = "avx2")]
fn members(class: &Class, text: &[u8; 16]) -> u32 {
    let bytes = load(text);
    // The shuffle goes by the low 4 bits, and answers 0 for a byte above 127.
    let low = _mm_shuffle_epi8(load(&class.nibbles), bytes);
    let row = _mm_shuffle_epi8(
        load(&ROWS),
        _mm_and_si128(_mm_srli_epi16::<4>(bytes), _mm_set1_epi8(15)),
    );
    let outside = _mm_cmpeq_epi8(_mm_and_si128(low, row), _mm_setzero_si128());
    let ascii = !_mm_movemask_epi8(outside) as u32 & 0xFFFF;
    if class.wide == Wide::All {
        ascii | _mm_movemask_epi8(bytes) as u32
    } else {
        ascii
    }
}

#[inline]
#[target_feature(enable = "avx2")]
fn members_many(class: &Class, text: &[u8; 64]) -> u64 {
    let nibbles = _mm256_broadcastsi128_si256(load(&class.nibbles));
    let rows = _mm256_broadcastsi128_si256(load(&ROWS));
    text.as_chunks::<32>().0.iter().rev().fold(0, |after, half| {
        let bytes = load_wide(half);
        let low = _mm256_shuffle_epi8(nibbles, bytes);
        let row = _mm256_shuffle_epi8(
            rows,
            _mm256_and_si256(_mm256_srli_epi16::<4>(bytes), _mm256_set1_epi8(15)),
        );
        let outside = _mm256_cmpeq_epi8(_mm256_and_si256(low, row), _mm256_setzero_si256());
        let ascii = !_mm256_movemask_epi8(outside) as u32;
        let wide = if class.wide == Wide::All {
            _mm256_movemask_epi8(bytes) as u32
        } else {
            0
        };
        after << 32 | u64::from(ascii | wide)
    })
}
