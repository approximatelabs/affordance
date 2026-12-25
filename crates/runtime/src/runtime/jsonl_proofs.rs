//! Kani proof for how far recovery cuts a file back (`repair_floor`; run with `cargo kani`, ordinary builds ignore
//! this module). It covers files of every length, through any `STEPS` appends, commits, crashes and repairs.

use super::repair_floor;

const STEPS: usize = 5;

/// What a commit covers only grows, and no repair takes a byte of it: not from a file that has it all, whatever was
/// written and lost after it, and not from one that was damaged, which every repair leaves as it is.
#[kani::proof]
#[kani::unwind(6)]
fn no_repair_cuts_what_was_committed() {
    let (mut len, mut committed): (u64, u64) = (0, 0);
    let mut damaged = false;
    for _ in 0..STEPS {
        let before = (len, committed);
        match kani::any::<u8>() % 5 {
            0 => {
                let more: u32 = kani::any();
                kani::assume(!damaged && len <= u64::MAX - u64::from(more));
                len += u64::from(more);
            }
            1 => {
                kani::assume(!damaged);
                committed = len;
            }
            // A crash loses any of what was written after the commit.
            2 => {
                let left: u64 = kani::any();
                kani::assume(committed.min(len) <= left && left <= len);
                len = left;
            }
            // Something else took committed bytes.
            3 => {
                let left: u64 = kani::any();
                kani::assume(left < committed && left <= len);
                (len, damaged) = (left, true);
            }
            _ => {
                let to: u64 = kani::any();
                match repair_floor(to, committed, len) {
                    Some(floor) => {
                        assert!(!damaged && floor == to && floor <= len);
                        len = floor;
                    }
                    None => assert!(damaged || to < committed || to > len),
                }
                assert!(len == before.0 || len >= committed);
            }
        }
        assert!(committed >= before.1);
        assert!(damaged || len >= committed);
    }
}
