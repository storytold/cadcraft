//! Bounded reads of local files.
//!
//! Reading a path with [`std::fs::read`] buffers until EOF, so a path naming an endless readable
//! device (for example `/dev/urandom` or a FIFO) exhausts process memory before any size check
//! runs (CWE-400). [`read_capped`] opens the path once, refuses anything that is not a regular
//! file, and reads through a reader limited to `max + 1` bytes so oversized input is rejected
//! before it is fully buffered.

#![cfg(not(target_arch = "wasm32"))]

use std::fs::OpenOptions;
use std::io::{self, Read};
use std::path::Path;

use cadcraft_doc::read_control::{ReadControl, ReadStage};

/// Read at most `max` bytes from the regular file at `path`.
///
/// Returns an error if the path is not a regular file, cannot be opened, or holds more than `max`
/// bytes. At most `max + 1` bytes are ever buffered, so an endless device cannot exhaust memory.
pub fn read_capped(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    read_capped_with(path, max, &ReadControl::default())
}

/// How much [`read_in_chunks`] reads between two calls of its `next`.
const CHUNK: usize = 8 << 20;

/// At most `cap` bytes of `reader`, read in chunks: before each, `next` is told how many bytes are
/// in, and its error stops the read. `length` is the length expected, only for the room reserved.
pub(crate) fn read_in_chunks(reader: impl Read, cap: u64, length: u64, mut next: impl FnMut(u64) -> io::Result<()>) -> io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    // Room for the file as its metadata gives it (up to the limit), so reading it doesn't grow the
    // buffer by doubling to as much as twice the file (a 164 MB drawing took a 256 MB buffer);
    // a wrong length only costs the growth it saves.
    let _ = buf.try_reserve_exact(usize::try_from(length.min(cap)).unwrap_or(0));
    let mut reader = reader.take(cap);
    let mut read = 0u64;
    loop {
        next(read)?;
        let n = (&mut reader).take(CHUNK as u64).read_to_end(&mut buf)? as u64;
        if n == 0 {
            return Ok(buf);
        }
        read += n;
    }
}

/// An error once `control` is cancelled, to stop a [`read_in_chunks`].
pub(crate) fn unless_cancelled(control: &ReadControl) -> io::Result<()> {
    if control.cancelled() { Err(io::Error::new(io::ErrorKind::Interrupted, "the read was cancelled")) } else { Ok(()) }
}

/// [`read_capped`] in chunks, reporting the bytes read of the file's length to `control` and
/// stopping with [`io::ErrorKind::Interrupted`] once it is cancelled.
pub fn read_capped_with(path: &Path, max: usize, control: &ReadControl) -> io::Result<Vec<u8>> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"));
    }
    // Read one byte past the limit so we can tell "exactly max" from "too big" without trusting
    // the metadata length (which a device may misreport).
    let cap = (max as u64).saturating_add(1);
    // The length is only for the progress shown and the room reserved; the limit is checked on
    // the bytes read.
    let length = meta.len();
    let buf = read_in_chunks(file, cap, length, |read| {
        unless_cancelled(control)?;
        control.report(ReadStage::ReadingFile, read, length);
        Ok(())
    })?;
    if buf.len() > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("file is larger than the {max}-byte limit")));
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regular-file reads accept the byte boundary and reject any larger payload.
    #[test]
    fn reads_within_limit_and_rejects_oversize() {
        let dir = std::env::temp_dir().join(format!("cadcraft-cr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("f.bin");
        std::fs::write(&p, vec![7u8; 100]).unwrap();
        assert_eq!(read_capped(&p, 100).unwrap().len(), 100);
        assert_eq!(read_capped(&p, 200).unwrap().len(), 100);
        assert!(read_capped(&p, 99).is_err());
        assert_eq!(read_capped(&p, usize::MAX).unwrap().len(), 100);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A read in several chunks returns the same bytes, keeps the limit, and reports the whole file
    /// read; a cancelled read stops before it reads anything (#3830).
    #[test]
    fn chunked_read_reports_progress_and_stops_when_cancelled() {
        let dir = std::env::temp_dir().join(format!("cadcraft-cr-chunks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("f.bin");
        let bytes: Vec<u8> = (0..2 * CHUNK + 5).map(|i| (i % 251) as u8).collect();
        std::fs::write(&p, &bytes).unwrap();
        let control = ReadControl::new();
        assert!(read_capped_with(&p, bytes.len(), &control).unwrap() == bytes, "the same bytes, in order");
        assert_eq!(control.progress(), (ReadStage::ReadingFile, Some(1.0)));
        assert!(read_capped_with(&p, bytes.len() - 1, &ReadControl::new()).is_err(), "one byte over the limit, past a chunk boundary");
        let cancelled = ReadControl::new();
        cancelled.cancel();
        assert_eq!(read_capped_with(&p, bytes.len(), &cancelled).unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert_eq!(cancelled.progress(), (ReadStage::Starting, None), "nothing was read");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// An endless device is rejected before its contents can be buffered.
    #[cfg(unix)]
    #[test]
    fn rejects_non_regular_file() {
        // /dev/zero is an endless readable device; it must be rejected, not buffered.
        let p = Path::new("/dev/zero");
        if p.exists() {
            assert!(read_capped(p, 8 << 20).is_err());
        }
    }
    /// Opening a FIFO without a writer returns an error without waiting for a peer.
    #[cfg(unix)]
    #[test]
    fn rejects_fifo_without_a_writer() {
        let dir = std::env::temp_dir().join(format!("cadcraft-cr-fifo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("pipe");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let started = std::time::Instant::now();
        assert_eq!(read_capped(&fifo, 1024).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
