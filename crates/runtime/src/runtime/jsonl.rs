//! One recovery policy for durable append-only JSONL, at every instance depth.
use serde::de::DeserializeOwned;
use std::{
    io::{BufRead, Write},
    marker::PhantomData,
    path::{Path, PathBuf},
};

/// The length a file of `len` bytes can be cut back to so that `to` of them stay. None when a commit covers bytes past
/// `to`, which are never cut off, or when the file does not have so many: made longer, it would end in zeros.
fn repair_floor(to: u64, committed: u64, len: u64) -> Option<u64> {
    (committed <= to && to <= len).then_some(to)
}

/// Cut a file back to its first `to` bytes, durably. `committed`: how many of them a commit covers. A file that
/// would lose one of those is left as it is.
pub(crate) fn cut_back(file: &std::fs::File, to: u64, committed: u64) -> std::io::Result<()> {
    let len = file.metadata()?.len();
    let Some(floor) = repair_floor(to, committed, len) else {
        return Err(std::io::Error::other(format!(
            "cannot cut its {len} bytes back to {to}, with {committed} committed; restore the file from a copy"
        )));
    };
    file.set_len(floor)?;
    file.sync_all()
}

pub(crate) struct Row<T> {
    pub offset: u64,
    pub len: usize,
    /// Where the next line starts (after this one's newline).
    pub end: u64,
    pub value: T,
}
pub(crate) struct JsonLines<T> {
    reader: std::io::BufReader<std::fs::File>,
    path: PathBuf,
    kind: &'static str,
    offset: u64,
    /// How many of the file's bytes a commit made durable. They are never moved or added to.
    committed: u64,
    done: bool,
    finish_line: bool,
    marker: PhantomData<T>,
}
impl<T: DeserializeOwned> JsonLines<T> {
    pub fn open(path: &Path, kind: &'static str, committed: u64) -> Result<Option<Self>, String> {
        Self::open_at(path, kind, 0, committed)
    }
    pub fn open_at(path: &Path, kind: &'static str, offset: u64, committed: u64) -> Result<Option<Self>, String> {
        use std::io::{Seek, SeekFrom};
        let mut file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        file.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
        Ok(Some(Self {
            reader: std::io::BufReader::new(file),
            path: path.into(),
            kind,
            offset,
            committed,
            done: false,
            finish_line: false,
            marker: PhantomData,
        }))
    }
    fn repair_torn(&self, bytes: &[u8]) -> Result<(), String> {
        let parent = self.path.parent().ok_or("JSONL path has no parent")?;
        let mut number = 0;
        let mut saved = loop {
            let name = if number == 0 {
                format!("torn-{}-{}.bin", self.kind, self.offset)
            } else {
                format!("torn-{}-{}-{number}.bin", self.kind, self.offset)
            };
            match std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(parent.join(name))
            {
                Ok(file) => break file,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
                Err(e) => return Err(e.to_string()),
            }
        };
        saved
            .write_all(bytes)
            .and_then(|_| saved.sync_all())
            .map_err(|e| e.to_string())?;
        std::fs::File::open(parent)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&self.path)
            .map_err(|e| e.to_string())?;
        cut_back(&file, self.offset, self.committed).map_err(|e| e.to_string())
    }
    fn next_row(&mut self) -> Result<Option<Row<T>>, String> {
        // Yield the final record before completing its terminator. Consumers can reject
        // semantic corruption (such as a store counter moving backwards) without editing
        // the file. Every recovery caller drains this iterator before opening for append.
        if self.finish_line {
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&self.path)
                .map_err(|e| e.to_string())?;
            file.write_all(b"\n")
                .and_then(|_| file.sync_all())
                .map_err(|e| e.to_string())?;
            self.finish_line = false;
            return Ok(None);
        }
        loop {
            let mut bytes = vec![];
            let count = self.reader.read_until(b'\n', &mut bytes).map_err(|e| e.to_string())?;
            if count == 0 {
                return Ok(None);
            }
            let newline = bytes.ends_with(b"\n");
            // A commit covers whole lines. One there without its end was changed after it was
            // committed, so it is not an append that a crash cut.
            if !newline && self.offset < self.committed {
                return Err(format!(
                    "a committed {} record has lost its line end ({} bytes are committed); restore the file from a copy",
                    self.kind, self.committed
                ));
            }
            let body = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
            let body = body.strip_suffix(b"\r").unwrap_or(body);
            // (A record is written with no white space around it: where a commit has some, a record was.)
            if self.offset < self.committed && (body.is_empty() || body.trim_ascii().len() < body.len()) {
                return Err(format!(
                    "a committed {} record is blank ({} bytes are committed); restore the file from a copy",
                    self.kind, self.committed
                ));
            }
            if body.is_empty() {
                self.offset += count as u64;
                continue;
            }
            let json = match serde_json::from_slice::<serde_json::Value>(body) {
                Ok(json) => json,
                Err(error)
                    if !newline
                        && error.is_eof()
                        && std::str::from_utf8(body).err().is_none_or(|e| e.error_len().is_none()) =>
                {
                    self.repair_torn(&bytes)?;
                    return Ok(None);
                }
                Err(error) => return Err(format!("invalid JSON: {error}")),
            };
            // A valid JSON value with a wrong record shape is corruption, never a torn write.
            let value = serde_json::from_value(json).map_err(|e| format!("invalid {} record: {e}", self.kind))?;
            let start = self.offset;
            self.finish_line = !newline;
            self.offset += count as u64 + u64::from(!newline);
            return Ok(Some(Row {
                offset: start,
                len: body.len(),
                end: self.offset,
                value,
            }));
        }
    }
}

impl<T: DeserializeOwned> Iterator for JsonLines<T> {
    type Item = Result<Row<T>, String>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        match self.next_row() {
            Ok(Some(row)) => Some(Ok(row)),
            Ok(None) => {
                self.done = true;
                None
            }
            Err(error) => {
                self.done = true;
                Some(Err(format!("{} at byte {}: {error}", self.path.display(), self.offset)))
            }
        }
    }
}

#[cfg(kani)]
#[path = "jsonl_proofs.rs"]
mod proofs;

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Debug, Deserialize, Serialize, PartialEq)]
    struct Record {
        text: String,
    }
    struct Files(PathBuf);
    impl Files {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "aff-jsonl-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn read(&self) -> Result<Vec<Record>, String> {
            self.read_committed(0)
        }
        fn read_committed(&self, committed: u64) -> Result<Vec<Record>, String> {
            JsonLines::<Record>::open(&self.0.join("records.jsonl"), "test", committed)?
                .unwrap()
                .map(|row| row.map(|r| r.value))
                .collect()
        }
    }
    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn every_byte_boundary_recovers_and_can_append_and_recover_again() {
        let committed = b"{\"text\":\"saved\"}\n";
        let next = serde_json::to_vec(&Record {
            text: "emoji 🦀 and 世界".into(),
        })
        .unwrap();
        for end in 1..next.len() {
            let files = Files::new();
            let path = files.0.join("records.jsonl");
            let mut original = committed.to_vec();
            original.extend_from_slice(&next[..end]);
            std::fs::write(&path, &original).unwrap();
            assert_eq!(
                files.read().unwrap(),
                vec![Record { text: "saved".into() }],
                "cut at {end}"
            );
            assert_eq!(std::fs::read(&path).unwrap(), committed);
            let saved = std::fs::read_dir(&files.0)
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| p.extension().is_some_and(|e| e == "bin"))
                .unwrap();
            assert_eq!(std::fs::read(saved).unwrap(), next[..end]);
            let mut append = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
            append.write_all(&next).unwrap(); // valid final record without LF is completed once
            assert_eq!(files.read().unwrap().len(), 2);
            let complete = std::fs::read(&path).unwrap();
            assert!(complete.ends_with(b"\n"));
            assert_eq!(files.read().unwrap().len(), 2);
            assert_eq!(std::fs::read(&path).unwrap(), complete);
        }
    }

    /// The same last line is a cut append where the commit ends before it, and damage where the
    /// commit covers any of it.
    #[test]
    fn a_line_without_its_end_is_repaired_past_the_commit_and_refused_within_it() {
        let saved = b"{\"text\":\"saved\"}\n".as_slice();
        for tail in [
            b"{\"text\":\"cut".as_slice(),
            b"{\"text\":\"whole\"}",
            b"{\"text\":\"a\"  ",
        ] {
            let files = Files::new();
            let path = files.0.join("records.jsonl");
            let bytes = [saved, tail].concat();
            std::fs::write(&path, &bytes).unwrap();
            for committed in [saved.len() + 1, bytes.len()] {
                let error = files.read_committed(committed as u64).unwrap_err();
                assert!(error.contains("has lost its line end"), "{error}");
                assert_eq!(std::fs::read(&path).unwrap(), bytes);
                assert_eq!(std::fs::read_dir(&files.0).unwrap().count(), 1);
            }
            files.read_committed(saved.len() as u64).unwrap();
            assert!(std::fs::read(&path).unwrap().ends_with(b"\n"));
        }
    }

    #[test]
    fn a_blank_line_is_passed_over_past_the_commit_and_refused_within_it() {
        let saved = b"{\"text\":\"saved\"}\n".as_slice();
        for blank in [b"\n".as_slice(), b"\r\n", b"\n\n\n", b"   ", b"\r\n\t"] {
            let files = Files::new();
            let bytes = [saved, blank, saved].concat();
            std::fs::write(files.0.join("records.jsonl"), &bytes).unwrap();
            assert_eq!(files.read_committed(saved.len() as u64).unwrap().len(), 2);
            for committed in [saved.len() + 1, bytes.len()] {
                let error = files.read_committed(committed as u64).unwrap_err();
                assert!(error.contains("record is blank"), "{error}");
            }
            assert_eq!(std::fs::read(files.0.join("records.jsonl")).unwrap(), bytes);
        }
    }

    /// What `jsonl_proofs.rs` proves for every length, tried here on the file itself.
    #[test]
    fn a_file_is_never_cut_below_its_commit_nor_made_longer() {
        let files = Files::new();
        let path = files.0.join("records.jsonl");
        for (len, committed, to) in (0..5).flat_map(|a| (0..7).flat_map(move |b| (0..7).map(move |c| (a, b, c)))) {
            let bytes = &b"{\"a\"}"[..len];
            std::fs::write(&path, bytes).unwrap();
            let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            let cut = cut_back(&file, to as u64, committed as u64);
            let kept = std::fs::read(&path).unwrap();
            let case = format!("{len} bytes, {committed} committed, cut back to {to}");
            assert_eq!(cut.is_ok(), committed <= to && to <= len, "{case}");
            assert_eq!(kept, if cut.is_ok() { &bytes[..to] } else { bytes }, "{case}");
            assert!(kept.len() >= committed.min(len), "{case}");
        }
    }

    #[test]
    fn complete_wrong_shapes_and_invalid_syntax_never_modify_the_file() {
        for tail in [
            b"{}".as_slice(),
            b"null",
            b"{\"text\":4}",
            b"{\"text\":]}",
            b"{\"text\":\"\xff",
            b"{\"text\":]\"\xf0\x9f",
        ] {
            for newline in [false, true] {
                let files = Files::new();
                let path = files.0.join("records.jsonl");
                let mut bytes = b"{\"text\":\"saved\"}\n".to_vec();
                bytes.extend_from_slice(tail);
                if newline {
                    bytes.push(b'\n')
                }
                std::fs::write(&path, &bytes).unwrap();
                assert!(files.read().is_err(), "accepted {tail:?}");
                assert_eq!(std::fs::read(&path).unwrap(), bytes);
                assert_eq!(std::fs::read_dir(&files.0).unwrap().count(), 1);
            }
        }
    }
}
