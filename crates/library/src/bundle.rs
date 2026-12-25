//! Files packed into one compressed block: how the binary carries `views/` and the default
//! tokenizer. The build script packs them (`bundle/pack.rs`) with their digest, so a program that
//! finds them already unpacked neither reads nor hashes them.
//!
//! A bundle is the files' digest (32 bytes), the size of the block unpacked (4 bytes, little
//! endian) and the block as a series of steps. A step copies bytes that follow it, then repeats
//! bytes already written: one byte with the two lengths (high half: how many bytes follow; low
//! half: how many repeat, less [`SHORTEST`]), what a half of 15 leaves over (bytes of 255, then a
//! smaller one), the bytes, and how far back the repeat starts (seven bits a byte, low ones
//! first; 0 for the distance used last). The last step ends with its bytes. Unpacked, the block
//! is each file's path length, size (4 bytes each), path and contents.

/// The shortest repeat worth a step.
pub const SHORTEST: usize = 4;

/// The packed bytes of a bundle, as the build script wrote them.
pub struct Bundle(pub &'static [u8]);

impl Bundle {
    /// SHA-256 over each file's path and contents, a zero byte after each.
    pub fn digest(&self) -> &'static [u8] {
        &self.0[..32]
    }

    /// The files, in order of their paths.
    pub fn files(&self) -> Vec<(String, Vec<u8>)> {
        let block = expand(&self.0[32..]);
        let (mut files, mut at) = (vec![], 0);
        let mut take = |n: usize| {
            at += n;
            &block[at - n..at]
        };
        let mut left = block.len();
        while left > 0 {
            let path = size(take(4));
            let contents = size(take(4));
            left -= 8 + path + contents;
            files.push((
                String::from_utf8_lossy(take(path)).into_owned(),
                take(contents).to_vec(),
            ));
        }
        files
    }
}

fn size(bytes: &[u8]) -> usize {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize
}

fn expand(packed: &[u8]) -> Vec<u8> {
    let length = size(packed);
    let (mut out, mut at, mut distance) = (Vec::with_capacity(length), 4, 0);
    let more = |half: usize, at: &mut usize| {
        let (mut n, mut last) = (half, if half == 15 { 255 } else { 0 });
        while last == 255 {
            last = packed[*at];
            *at += 1;
            n += last as usize;
        }
        n
    };
    while out.len() < length {
        let step = packed[at] as usize;
        at += 1;
        let fresh = more(step >> 4, &mut at);
        let repeated = more(step & 15, &mut at) + SHORTEST;
        out.extend_from_slice(&packed[at..at + fresh]);
        at += fresh;
        if out.len() == length {
            break;
        }
        let (mut back, mut shift) = (0, 0);
        loop {
            back |= (packed[at] as usize & 127) << shift;
            shift += 7;
            at += 1;
            if packed[at - 1] < 128 {
                break;
            }
        }
        if back > 0 {
            distance = back;
        }
        // A repeat may run into the bytes it writes itself: a run of one byte is a distance of 1.
        let start = out.len() - distance;
        let mut left = repeated;
        while left > 0 {
            let n = left.min(out.len() - start);
            out.extend_from_within(start..start + n);
            left -= n;
        }
    }
    out
}

#[cfg(test)]
#[path = "bundle/pack.rs"] // Spelled out for the build script, which includes this file by its path.
mod pack;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bundle_unpacks_to_the_files_it_was_packed_from() {
        let mixed: Vec<u8> = (0..5000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        let text = "a line of a template, much like the others\n".repeat(40);
        let files: Vec<(String, Vec<u8>)> = [
            ("a/empty", vec![]),
            ("a/mixed.bin", mixed.clone()),
            ("a/mixed again.bin", [&mixed[..], b"!", &mixed[100..]].concat()),
            ("b/run", vec![b'x'; 1000]),
            ("b/text \u{e9}.md", text.clone().into_bytes()),
            ("c/short", b"abc".to_vec()),
            ("c/text, edited.md", text.replace("line of", "part of").into_bytes()),
        ]
        .map(|(path, contents)| (path.to_string(), contents))
        .into();
        for n in 0..=files.len() {
            let packed: &'static [u8] = pack::pack(&files[..n]).leak();
            let bundle = Bundle(packed);
            assert!(bundle.files() == files[..n], "{n} files");
            let mut hash = crate::sha256::Sha256::new();
            for (path, contents) in &files[..n] {
                for part in [path.as_bytes(), &[0], contents, &[0]] {
                    hash.update(part);
                }
            }
            assert_eq!(bundle.digest(), hash.finalize());
        }
        let packed = pack::pack(&files).len();
        assert!(packed < 6200, "{packed} bytes for 5,000 bytes that do not repeat");
    }
}
