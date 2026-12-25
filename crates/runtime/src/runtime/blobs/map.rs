//! A file mapped into memory to be read.
use std::ffi::{c_int, c_void};
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::ptr::{self, NonNull};

/// `off_t`. It has 64 bits, except in glibc and Android's C library for a 32-bit machine.
#[cfg(not(all(target_pointer_width = "32", any(target_env = "gnu", target_os = "android"))))]
type Offset = i64;
#[cfg(all(target_pointer_width = "32", any(target_env = "gnu", target_os = "android")))]
type Offset = i32;

unsafe extern "C" {
    fn mmap(address: *mut c_void, len: usize, access: c_int, flags: c_int, file: c_int, from: Offset) -> *mut c_void;
    fn munmap(address: *mut c_void, len: usize) -> c_int;
}

/// The bytes a file has when it is mapped.
pub(super) struct Map {
    start: NonNull<u8>,
    len: usize,
}

impl Map {
    /// Map the whole of `file`, which may be closed afterwards.
    ///
    /// # Safety
    /// Nobody may write to the file or shorten it while the map exists: its bytes are borrowed as
    /// a slice that does not change, and reading past the end of the file kills the process.
    pub(super) unsafe fn new(file: &File) -> io::Result<Map> {
        // Linux and macOS give these the same values.
        const PROT_READ: c_int = 1;
        const MAP_SHARED: c_int = 1;
        let len = file.metadata()?.len();
        // A slice has at most `isize::MAX` bytes.
        let len = isize::try_from(len).map_err(|_| io::Error::from(io::ErrorKind::FileTooLarge))? as usize;
        if len == 0 {
            // There is no map of zero bytes.
            let start = NonNull::dangling();
            return Ok(Map { start, len });
        }
        // SAFETY: with no address asked for, the kernel picks one where nothing is mapped, so no
        // memory in use changes. The descriptor is open for the length of the call.
        let start = unsafe { mmap(ptr::null_mut(), len, PROT_READ, MAP_SHARED, file.as_raw_fd(), 0) };
        // A failure is the address -1 (`MAP_FAILED`).
        match NonNull::new(start.cast::<u8>()) {
            Some(start) if start.as_ptr().addr() != usize::MAX => Ok(Map { start, len }),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

impl std::ops::Deref for Map {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        // SAFETY: `start` is the address of `len` readable bytes that stay mapped until `self` is
        // dropped, and that nobody changes (`new` requires it). If `len` is 0 it is dangling, as
        // an empty slice allows.
        unsafe { std::slice::from_raw_parts(self.start.as_ptr(), self.len) }
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        if self.len > 0 {
            // SAFETY: `new` mapped exactly these bytes, this is the only time they are unmapped,
            // and every slice of them borrowed `self`.
            unsafe { munmap(self.start.as_ptr().cast(), self.len) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Map;
    use std::fs::File;

    fn temporary(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("affordance-map-{}-{name}", std::process::id()))
    }

    #[test]
    fn a_map_has_the_bytes_of_its_file_after_the_file_is_closed_and_removed() {
        let path = temporary("bytes");
        for len in [0, 1, 4095, 4096, 4097, 300_000] {
            let bytes: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            std::fs::write(&path, &bytes).unwrap();
            let file = File::open(&path).unwrap();
            // SAFETY: only this test knows the file, and it does not write it again.
            let map = unsafe { Map::new(&file) }.unwrap();
            drop(file);
            std::fs::remove_file(&path).unwrap();
            assert!(map[..] == bytes, "{len} bytes");
        }
    }

    #[test]
    fn a_file_that_cannot_be_mapped_is_an_error() {
        let path = temporary("unreadable");
        std::fs::write(&path, "text").unwrap();
        let file = File::options().append(true).open(&path).unwrap();
        // SAFETY: only this test knows the file, and it does not write it again.
        let mapped = unsafe { Map::new(&file) }.map(|_| ()).map_err(|e| e.kind());
        std::fs::remove_file(&path).unwrap();
        assert_eq!(mapped, Err(std::io::ErrorKind::PermissionDenied));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_dropped_map_is_unmapped() {
        let path = temporary("dropped");
        std::fs::write(&path, vec![7; 10_000]).unwrap();
        // SAFETY: only this test knows the file, and it does not write it again.
        let map = unsafe { Map::new(&File::open(&path).unwrap()) }.unwrap();
        let name = path.to_str().unwrap();
        let mapped = || std::fs::read_to_string("/proc/self/maps").unwrap().contains(name);
        assert!(mapped());
        drop(map);
        assert!(!mapped());
        std::fs::remove_file(&path).unwrap();
    }
}
