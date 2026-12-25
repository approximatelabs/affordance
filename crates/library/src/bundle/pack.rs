//! Packing a bundle (the format is described in `src/bundle.rs`): the build script's half.
use super::SHORTEST;
use crate::sha256::Sha256;

/// How many earlier places with the same next bytes are tried for the longest repeat.
const TRIES: usize = 32;
const HASH_BITS: u32 = 17;
const NONE: u32 = u32::MAX;

/// `files` (path and contents, in order of their paths) as a bundle.
pub fn pack(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let (mut hash, mut block) = (Sha256::new(), vec![]);
    for (path, contents) in files {
        hash.update(path);
        hash.update([0]);
        hash.update(contents);
        hash.update([0]);
        for part in [path.as_bytes(), contents] {
            block.extend((part.len() as u32).to_le_bytes());
        }
        block.extend(path.as_bytes());
        block.extend(contents);
    }
    let mut out = hash.finalize().to_vec();
    out.extend((block.len() as u32).to_le_bytes());
    compress(&block, &mut out);
    out
}

fn hash(bytes: &[u8]) -> usize {
    let word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    (word.wrapping_mul(0x9e37_79b1) >> (32 - HASH_BITS)) as usize
}

fn common(block: &[u8], a: usize, b: usize) -> usize {
    let mut n = 0;
    while b + n + 8 <= block.len() && block[a + n..a + n + 8] == block[b + n..b + n + 8] {
        n += 8;
    }
    while b + n < block.len() && block[a + n] == block[b + n] {
        n += 1;
    }
    n
}

fn compress(block: &[u8], out: &mut Vec<u8>) {
    // The last place each hash was seen, and before each place the one with the same hash.
    let (mut last, mut before) = (vec![NONE; 1 << HASH_BITS], vec![NONE; block.len()]);
    let (mut at, mut written, mut distance, mut seen) = (0, 0, 0, 0);
    while at + SHORTEST <= block.len() {
        while seen <= at {
            let h = hash(&block[seen..]);
            before[seen] = std::mem::replace(&mut last[h], seen as u32);
            seen += 1;
        }
        // The distance used last costs one byte, so it wins ties and near ties.
        let (mut length, mut back) = (0, 0);
        if distance > 0 && distance <= at {
            length = common(block, at - distance, at);
            back = distance;
        }
        let (mut place, mut tries) = (before[at], TRIES);
        while place != NONE && tries > 0 {
            let n = common(block, place as usize, at);
            if n > length + 2 {
                (length, back) = (n, at - place as usize);
            }
            place = before[place as usize];
            tries -= 1;
        }
        if length < SHORTEST {
            at += 1;
            continue;
        }
        step(
            &block[written..at],
            length,
            if back == distance { 0 } else { back },
            out,
        );
        distance = back;
        at += length;
        written = at;
        while seen < at && seen + SHORTEST <= block.len() {
            let h = hash(&block[seen..]);
            before[seen] = std::mem::replace(&mut last[h], seen as u32);
            seen += 1;
        }
    }
    if written < block.len() {
        step(&block[written..], SHORTEST, 0, out);
        out.pop();
    }
}

fn step(fresh: &[u8], repeated: usize, back: usize, out: &mut Vec<u8>) {
    let halves = [fresh.len(), repeated - SHORTEST];
    out.push((halves[0].min(15) << 4 | halves[1].min(15)) as u8);
    for half in halves {
        if half >= 15 {
            out.extend(std::iter::repeat_n(255, (half - 15) / 255));
            out.push(((half - 15) % 255) as u8);
        }
    }
    out.extend(fresh);
    let mut back = back;
    while back >= 128 {
        out.push(back as u8 | 128);
        back >>= 7;
    }
    out.push(back as u8);
}
