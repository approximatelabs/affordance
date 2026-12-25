//! SHA-256 (FIPS 180-4): the identity of a tokenizer file, a prompt, a blob, a recovery image and
//! the bundled library. It uses the processor's SHA instructions where an x86-64 processor has
//! them. The build script compiles this file too, so it depends on nothing else in the crate.

/// A hash in progress. A clone keeps the state reached so far: the runtime keeps clones taken
/// part way through a prompt and hashes the next prompt from the last one they agree on.
#[derive(Clone, Debug)]
pub struct Sha256 {
    state: [u32; 8],
    /// Bytes hashed so far, those waiting in `block` included.
    length: u64,
    block: [u8; 64],
}

const INITIAL: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub const fn new() -> Self {
        Sha256 {
            state: INITIAL,
            length: 0,
            block: [0; 64],
        }
    }

    pub fn update(&mut self, data: impl AsRef<[u8]>) {
        let mut data = data.as_ref();
        let waiting = self.waiting();
        self.length = self.length.wrapping_add(data.len() as u64);
        if waiting > 0 {
            let taken = data.len().min(64 - waiting);
            self.block[waiting..waiting + taken].copy_from_slice(&data[..taken]);
            data = &data[taken..];
            if waiting + taken < 64 {
                return;
            }
            compress(&mut self.state, &self.block);
        }
        let (blocks, rest) = data.split_at(data.len() - data.len() % 64);
        compress(&mut self.state, blocks);
        self.block[..rest.len()].copy_from_slice(rest);
    }

    /// The digest of what has been hashed so far. Hashing can go on after it.
    pub fn finalize(&self) -> [u8; 32] {
        finish(self.state, self.length, &self.block[..self.waiting()])
    }

    pub fn digest(data: impl AsRef<[u8]>) -> [u8; 32] {
        let data = data.as_ref();
        let (blocks, rest) = data.split_at(data.len() - data.len() % 64);
        let mut state = INITIAL;
        compress(&mut state, blocks);
        finish(state, data.len() as u64, rest)
    }

    /// How much of `block` is waiting to be hashed.
    fn waiting(&self) -> usize {
        (self.length % 64) as usize
    }
}

/// Hash the message's end: `rest`, a one bit, and the length in bits in the last eight bytes.
fn finish(mut state: [u32; 8], length: u64, rest: &[u8]) -> [u8; 32] {
    let mut last = [0; 128];
    last[..rest.len()].copy_from_slice(rest);
    last[rest.len()] = 0x80;
    let end = if rest.len() < 56 { 64 } else { 128 };
    last[end - 8..end].copy_from_slice(&length.wrapping_mul(8).to_be_bytes());
    compress(&mut state, &last[..end]);
    let mut digest = [0; 32];
    for (bytes, word) in digest.chunks_exact_mut(4).zip(state) {
        bytes.copy_from_slice(&word.to_be_bytes());
    }
    digest
}

/// `bytes` in lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    let digit = |nibble: u8| b"0123456789abcdef"[nibble as usize] as char;
    bytes.iter().flat_map(|b| [digit(b >> 4), digit(b & 15)]).collect()
}

/// The first 32 bits of the fractional parts of the cube roots of the first 64 primes.
const ROUNDS: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
    0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
    0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
    0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
    0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
    0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
    0xc67178f2,
];

/// Hash whole 64-byte blocks into `state`.
fn compress(state: &mut [u32; 8], blocks: &[u8]) {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("sha") && is_x86_feature_detected!("sse4.1") && is_x86_feature_detected!("ssse3") {
        // SAFETY: the processor has the instructions the function is compiled for.
        return unsafe { compress_x86(state, blocks) };
    }
    compress_portable(state, blocks);
}

fn compress_portable(state: &mut [u32; 8], blocks: &[u8]) {
    for block in blocks.chunks_exact(64) {
        let mut w = [0u32; 16];
        for (word, bytes) in w.iter_mut().zip(block.chunks_exact(4)) {
            *word = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for (i, constant) in ROUNDS.iter().enumerate() {
            if i >= 16 {
                let (w15, w2) = (w[(i + 1) % 16], w[(i + 14) % 16]);
                let s0 = w15.rotate_right(7) ^ w15.rotate_right(18) ^ (w15 >> 3);
                let s1 = w2.rotate_right(17) ^ w2.rotate_right(19) ^ (w2 >> 10);
                w[i % 16] = w[i % 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[(i + 9) % 16])
                    .wrapping_add(s1);
            }
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(choice)
                .wrapping_add(*constant)
                .wrapping_add(w[i % 16]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            (h, g, f, e, d, c, b, a) = (
                g,
                f,
                e,
                d.wrapping_add(t1),
                c,
                b,
                a,
                t1.wrapping_add(s0).wrapping_add(majority),
            );
        }
        for (word, add) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *word = word.wrapping_add(add);
        }
    }
}

/// The same with the SHA extensions, which take the state as the word pairs ABEF and CDGH and do
/// two rounds an instruction, four words of the message schedule at a time.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sha,sse2,ssse3,sse4.1")]
fn compress_x86(state: &mut [u32; 8], blocks: &[u8]) {
    use std::arch::x86_64::*;
    let words = |a: u32, b: u32, c: u32, d: u32| _mm_set_epi32(a as i32, b as i32, c as i32, d as i32);
    let big_endian = _mm_set_epi64x(0x0c0d0e0f_08090a0b, 0x04050607_00010203);
    let load = |bytes: &[u8]| {
        let bytes: &[u8; 16] = bytes.try_into().unwrap();
        // SAFETY: the load reads the 16 bytes of `bytes` and needs no alignment.
        _mm_shuffle_epi8(unsafe { _mm_loadu_si128(bytes.as_ptr().cast()) }, big_endian)
    };
    // The next four words of the schedule: w[t-16] + s0(w[t-15]) + w[t-7] + s1(w[t-2]).
    let next = |w16, w12, w8, w4| {
        let sum = _mm_add_epi32(_mm_sha256msg1_epu32(w16, w12), _mm_alignr_epi8::<4>(w4, w8));
        _mm_sha256msg2_epu32(sum, w4)
    };
    let four_rounds = |abef: &mut __m128i, cdgh: &mut __m128i, w, i: usize| {
        let k = &ROUNDS[i * 4..i * 4 + 4];
        let wk = _mm_add_epi32(w, words(k[3], k[2], k[1], k[0]));
        *cdgh = _mm_sha256rnds2_epu32(*cdgh, *abef, wk);
        *abef = _mm_sha256rnds2_epu32(*abef, *cdgh, _mm_shuffle_epi32::<0x0e>(wk));
    };
    let [a, b, c, d, e, f, g, h] = *state;
    let (mut abef, mut cdgh) = (words(a, b, e, f), words(c, d, g, h));
    for block in blocks.chunks_exact(64) {
        let (abef_before, cdgh_before) = (abef, cdgh);
        let (mut w0, mut w1) = (load(&block[..16]), load(&block[16..32]));
        let (mut w2, mut w3) = (load(&block[32..48]), load(&block[48..]));
        for i in 0..4 {
            if i > 0 {
                w0 = next(w0, w1, w2, w3);
                w1 = next(w1, w2, w3, w0);
                w2 = next(w2, w3, w0, w1);
                w3 = next(w3, w0, w1, w2);
            }
            four_rounds(&mut abef, &mut cdgh, w0, i * 4);
            four_rounds(&mut abef, &mut cdgh, w1, i * 4 + 1);
            four_rounds(&mut abef, &mut cdgh, w2, i * 4 + 2);
            four_rounds(&mut abef, &mut cdgh, w3, i * 4 + 3);
        }
        abef = _mm_add_epi32(abef, abef_before);
        cdgh = _mm_add_epi32(cdgh, cdgh_before);
    }
    let halves = |v: __m128i| {
        let (high, low) = (_mm_extract_epi64::<1>(v) as u64, _mm_extract_epi64::<0>(v) as u64);
        [(high >> 32) as u32, high as u32, (low >> 32) as u32, low as u32]
    };
    let ([a, b, e, f], [c, d, g, h]) = (halves(abef), halves(cdgh));
    *state = [a, b, c, d, e, f, g, h];
}

#[cfg(test)]
mod tests {
    use super::*;

    // The examples of FIPS 180-4 and NIST's long message.
    const KNOWN: [(&str, usize, &str); 5] = [
        (
            "",
            1,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            "abc",
            1,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
        (
            "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            1,
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
        ),
        (
            "abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu",
            1,
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1",
        ),
        (
            "a",
            1_000_000,
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
        ),
    ];

    #[test]
    fn known_messages_hash_to_their_published_digests() {
        for (text, times, digest) in KNOWN {
            assert_eq!(hex(&Sha256::digest(text.repeat(times))), digest);
        }
    }

    #[test]
    fn the_digest_does_not_depend_on_how_the_message_is_split() {
        let data: Vec<u8> = (0..1000u32).map(|i| (i * 7 + i / 13) as u8).collect();
        for length in 0..300 {
            let whole = Sha256::digest(&data[..length]);
            for cut in [0, 1, 55, 56, 63, 64, 65, 128, 200]
                .into_iter()
                .filter(|c| *c <= length)
            {
                let mut hash = Sha256::new();
                hash.update(&data[..cut]);
                let part_way = hash.clone();
                hash.update(&data[cut..length]);
                assert_eq!(hash.finalize(), whole, "{length} bytes cut at {cut}");
                let mut resumed = part_way;
                for byte in &data[cut..length] {
                    resumed.update([*byte]);
                }
                assert_eq!(resumed.finalize(), whole, "{length} bytes one at a time from {cut}");
            }
        }
    }

    #[test]
    fn the_portable_rounds_equal_the_ones_used() {
        let data: Vec<u8> = (0..64 * 9u32).map(|i| (i * 31 + i / 7) as u8).collect();
        let (mut used, mut portable) = (INITIAL, INITIAL);
        compress(&mut used, &data);
        compress_portable(&mut portable, &data);
        assert_eq!(used, portable);
    }
}
