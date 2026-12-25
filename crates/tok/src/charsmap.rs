//! The `Precompiled` normalizer: the map that SentencePiece compiles into a model, from texts to what they
//! become.

use super::clusters;
use super::unicode::Change;

#[derive(Clone, Debug)]
pub struct Charsmap {
    /// The texts, as a double array in the layout of the Darts library.
    units: Vec<u32>,
    /// What they become, with a zero character after each.
    forms: String,
}

/// The bytes of standard or URL-safe base64, without regard to white space and padding.
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut have) = (0u32, 0u8);
    for c in text.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
        }
    }
    Some(out)
}

impl Charsmap {
    /// The map in the base64 of a `precompiled_charsmap`.
    pub fn read(base64: &str) -> Result<Charsmap, String> {
        let broken = |what: &str| format!("the `precompiled_charsmap` {what}; the file may be damaged");
        let bytes = base64_decode(base64).ok_or_else(|| broken("is not base64"))?;
        // The bytes of the double array come first, and before them how many there are.
        let (length, rest) = bytes.split_first_chunk().ok_or_else(|| broken("is too short"))?;
        let length = u32::from_le_bytes(*length) as usize / 4 * 4;
        let (units, forms) = rest.split_at_checked(length).ok_or_else(|| broken("is too short"))?;
        Ok(Charsmap {
            units: units
                .as_chunks()
                .0
                .iter()
                .map(|unit| u32::from_le_bytes(*unit))
                .collect(),
            forms: String::from_utf8(forms.to_vec()).map_err(|_| broken("does not hold UTF-8"))?,
        })
    }
}

/// How far the units after this one are from it.
fn offset(unit: u32) -> usize {
    (unit as usize >> 10) << ((unit & 1 << 9) >> 6)
}

impl Charsmap {
    /// What the shortest text in the map that `text` starts with becomes.
    fn get(&self, text: &str) -> Option<&str> {
        let unit = |at: usize| self.units.get(at).copied();
        let mut at = offset(unit(0)?);
        for b in text.bytes().take_while(|&b| b != 0) {
            at ^= usize::from(b);
            let next = unit(at).filter(|unit| unit & (1 << 31 | 0xFF) == u32::from(b))?;
            at ^= offset(next);
            // A text ends here.
            if next & 1 << 8 != 0 {
                let form = self.forms.get((unit(at)? & !(1 << 31)) as usize..)?;
                return form.split('\0').next();
            }
        }
        None
    }

    /// What becomes of a text, unless nothing does. A short grapheme cluster is looked up as a whole, and then
    /// all of it becomes what the start of it does. In any other each character is looked up.
    pub fn apply(&self, text: &str) -> Option<Vec<Change>> {
        let mut out = Vec::with_capacity(text.len());
        let mut changed = false;
        let mut put = |old: &str, new: Option<&str>| {
            let Some(new) = new else {
                return out.extend(old.chars().map(|c| (c, 0)));
            };
            changed = true;
            let (before, after) = (old.chars().count(), new.chars().count());
            out.extend(new.chars().enumerate().map(|(i, c)| (c, i32::from(i >= before))));
            if after < before
                && let Some(last) = out.last_mut()
            {
                last.1 -= (before - after) as i32;
            }
        };
        let mut rest = text;
        while !rest.is_empty() {
            let (cluster, after) = rest.split_at(clusters::first_end(rest));
            rest = after;
            let whole = if cluster.len() < 6 { self.get(cluster) } else { None };
            if whole.is_some() {
                put(cluster, whole);
                continue;
            }
            for (at, c) in cluster.char_indices() {
                let c = &cluster[at..at + c.len_utf8()];
                put(c, self.get(c));
            }
        }
        changed.then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(bytes: &[u8]) -> Result<Charsmap, String> {
        const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let digits = bytes.chunks(3).flat_map(|chunk| {
            let bits = (0..3).fold(0, |bits, i| bits << 8 | usize::from(chunk.get(i).copied().unwrap_or(0)));
            (0..=chunk.len()).map(move |i| char::from(DIGITS[bits >> (18 - 6 * i) & 63]))
        });
        Charsmap::read(&digits.collect::<String>())
    }

    /// "ﬁ" becomes "fi", an "e" with an acute accent after it "é", and a soft hyphen nothing.
    fn small() -> Vec<u8> {
        let mut units = [0_u32; 256];
        for (at, unit) in [
            (0, 0x400),
            (0xEF ^ 1, 0x3B0EF),
            (0xAC ^ 2, 0x2ACAC),
            (0x81 ^ 5, 0x23181),
            (8, 0x8000_0000),
            (0x65 ^ 1, 0x19C65),
            (0xCC ^ 3, 0x324CC),
            (0x81 ^ 6, 0x23981),
            (9, 0x8000_0003),
            (0xC2 ^ 1, 0x31CC2),
            (0xAD ^ 4, 0x2B9AD),
            (7, 0x8000_0006),
        ] {
            units[at] = unit;
        }
        let mut bytes = 1024_u32.to_le_bytes().to_vec();
        bytes.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
        bytes.extend("fi\0é\0\0".bytes());
        bytes
    }

    #[test]
    fn a_map_changes_short_clusters_and_characters() {
        let map = read(&small()).expect("a map");
        for (text, new) in [
            ("ﬁe\u{301}x", vec![('f', 0), ('i', 1), ('é', -1), ('x', 0)]),
            ("a\u{AD}b", vec![('a', -1), ('b', 0)]),
            // All of a cluster becomes what its start does, and a long one goes by character.
            ("e\u{301}\u{302}", vec![('é', -2)]),
            (
                "e\u{301}\u{302}\u{303}ﬁ",
                vec![
                    ('e', 0),
                    ('\u{301}', 0),
                    ('\u{302}', 0),
                    ('\u{303}', 0),
                    ('f', 0),
                    ('i', 1),
                ],
            ),
        ] {
            assert_eq!(map.apply(text), Some(new), "{text:?}");
        }
        assert_eq!(map.apply("e\u{302}, fi"), None);
    }

    #[test]
    fn a_damaged_map_is_refused_or_changes_nothing() {
        let whole = small();
        for bytes in [&whole[..3], &whole[..1000]] {
            let error = read(bytes).unwrap_err();
            assert!(error.contains("is too short"), "{error}");
        }
        assert!(read(&[0, 0, 0, 0, 0xFF]).unwrap_err().contains("UTF-8"));
        let bad = Charsmap::read("~").unwrap_err();
        assert!(bad.contains("base64"), "{bad}");
        assert_eq!(read(&[0; 4]).expect("no units").apply("ﬁ"), None);
        let mut far = whole;
        far[4 + 4 * 8..][..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(read(&far).expect("a map").apply("ﬁ"), None);
    }
}
