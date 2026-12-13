//! The store a host keeps: one append-only file of relay envelopes.
//!
//! A relay's counter has to survive the process, so a host hands
//! [`LiveRelay::with_journal`](crate::LiveRelay::with_journal) a
//! [`Journal`](craft_live_relay::Journal) it can reopen. [`FileJournal`] is that store: one
//! length-prefixed record per accepted envelope, flushed with `fsync` before [`Journal::append`]
//! returns, and refused at open when the file ends in a torn record.
//!
//! The file is the only copy — the adapter keeps no journal of its own next to it. A host that
//! restarts opens the same path, hands it to
//! [`LiveRelay::restore`](crate::LiveRelay::restore) with the checkpoint that matches the file's
//! head, and the sequence continues where it stopped. A file that is shorter than the validated
//! prefix (a record was lost) or longer than it (someone else wrote) is refused instead of being
//! replayed: the sequence then does not move, because the store never answered.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use craft_live_relay::Journal;

use crate::metrics::Counters;

/// The bytes a store file starts with. A file that does not begin with them is not this store.
pub const STORE_MAGIC: &[u8; 8] = b"CADCJRN1";

/// The largest record the store accepts. A length field above it is a corrupt file, not a record:
/// one relay envelope carries one change set, far below this bound.
pub const STORE_RECORD_LIMIT: usize = 64 * 1024 * 1024;

/// Bytes of the little-endian length that precedes every record.
const LENGTH_BYTES: usize = 4;

/// Why a store could not be opened, read back or appended to.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The file system refused an operation the store cannot continue without.
    #[error("store {path}: {step} failed: {source}")]
    Io {
        /// The store file.
        path: PathBuf,
        /// What the store was doing.
        step: &'static str,
        /// What the file system reported.
        source: std::io::Error,
    },
    /// The file is too short for [`STORE_MAGIC`] or starts with other bytes.
    #[error("store {path} does not begin with {magic:?}: it is not this store", magic = std::str::from_utf8(STORE_MAGIC).unwrap_or("the store magic"))]
    Header {
        /// The store file.
        path: PathBuf,
    },
    /// A record ends before its payload does: the write was interrupted, the file was truncated
    /// or someone appended a partial record. The complete records before it stay readable, but
    /// the store refuses to continue from a file it cannot trust.
    #[error("store {path}: a record at byte {offset} is torn; {kept} record(s) before it are complete")]
    TornTail {
        /// The store file.
        path: PathBuf,
        /// Where the torn record starts.
        offset: u64,
        /// How many complete records precede it.
        kept: usize,
    },
    /// A length field is zero or above [`STORE_RECORD_LIMIT`]: the file is corrupt, not torn.
    #[error("store {path}: the record at byte {offset} claims {length} bytes")]
    Record {
        /// The store file.
        path: PathBuf,
        /// Where the record starts.
        offset: u64,
        /// The length field it holds.
        length: u64,
    },
    /// The file is no longer the bytes this store validated: a record was lost or an outsider
    /// wrote. Replaying it could skip or repeat a version.
    #[error("store {path}: the file changed after it was opened (opened at {expected} bytes, {actual} now)")]
    Changed {
        /// The store file.
        path: PathBuf,
        /// The length the store validated.
        expected: u64,
        /// The length the file has now.
        actual: u64,
    },
    /// A previous append failed and the file could not be put back at its durable prefix, so no
    /// later operation can promise the prefix is intact.
    #[error("store {path} is unusable after: {reason}")]
    Broken {
        /// The store file.
        path: PathBuf,
        /// Why the rollback failed.
        reason: String,
    },
}

/// What the store remembers about the file it validated.
struct Durable {
    entries: usize,
    len: u64,
    broken: Option<String>,
}

/// One append-only file behind the relay, opened by the host that owns it.
///
/// `open` validates everything already written; `append` adds one record and flushes it with
/// `fsync` before answering, so the relay's sequence is acknowledged only after the bytes are
/// durable. A failed append is rolled back to the validated prefix (and the store is marked
/// unusable if even that fails), so the sequence never advances over a half-written record.
pub struct FileJournal {
    path: PathBuf,
    durable: Mutex<Durable>,
    counters: Option<Arc<Counters>>,
}

impl FileJournal {
    /// Open or create the store at `path`.
    ///
    /// A missing or empty file becomes an empty store. A file that ends in a torn record, holds
    /// an impossible length, does not start with [`STORE_MAGIC`] or is not a file is refused, and
    /// the caller starts no relay on it: nothing is replayed, so no sequence moves.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, StoreError> {
        Self::open_with(path.into(), None)
    }

    /// Open the same store and count its bytes and its refusals into `counters`, the ones the
    /// host's `/metrics` publishes.
    pub fn open_metered(path: impl Into<PathBuf>, counters: Arc<Counters>) -> Result<Self, StoreError> {
        Self::open_with(path.into(), Some(counters))
    }

    fn open_with(path: PathBuf, counters: Option<Arc<Counters>>) -> Result<Self, StoreError> {
        match Self::open_checked(path) {
            Ok(mut store) => {
                if let Some(counters) = &counters {
                    counters.journal_bytes(store.len());
                }
                store.counters = counters;
                Ok(store)
            }
            Err(error) => {
                if let Some(counters) = &counters {
                    counters.store_refused(&error);
                }
                Err(error)
            }
        }
    }

    fn open_checked(path: PathBuf) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|source| StoreError::Io { path: path.clone(), step: "create the directory", source })?;
        }
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            Err(source) => return Err(StoreError::Io { path, step: "read", source }),
        };
        let (entries, len) = if bytes.is_empty() {
            create(&path)?;
            (0, STORE_MAGIC.len() as u64)
        } else {
            (records(&path, &bytes)?.len(), bytes.len() as u64)
        };
        Ok(Self { path, durable: Mutex::new(Durable { entries, len, broken: None }), counters: None })
    }

    /// The path the store keeps.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// How many complete records the store holds.
    pub fn entries(&self) -> usize {
        self.lock().entries
    }

    /// The durable length of the file, header included.
    pub fn len(&self) -> u64 {
        self.lock().len
    }

    /// Whether the store holds no record.
    pub fn is_empty(&self) -> bool {
        self.entries() == 0
    }

    /// Every record, oldest first, or why the file can no longer be read as this store.
    pub fn read(&self) -> Result<Vec<Vec<u8>>, StoreError> {
        let result = self.read_all_checked();
        match &result {
            Ok(_) => self.note_bytes(),
            Err(error) => self.note_refusal(error),
        }
        result
    }

    /// Append one record and flush it with `fsync`; on failure the file is back at its previous
    /// length, so the version the record would have carried is not durable.
    pub fn append(&self, entry: &[u8]) -> Result<(), StoreError> {
        let result = self.append_checked(entry);
        match &result {
            Ok(()) => self.note_bytes(),
            Err(error) => self.note_refusal(error),
        }
        result
    }

    fn note_bytes(&self) {
        if let Some(counters) = &self.counters {
            counters.journal_bytes(self.len());
        }
    }

    fn note_refusal(&self, error: &StoreError) {
        if let Some(counters) = &self.counters {
            counters.store_refused(error);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Durable> {
        self.durable.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn read_all_checked(&self) -> Result<Vec<Vec<u8>>, StoreError> {
        let state = self.lock();
        if let Some(reason) = &state.broken {
            return Err(StoreError::Broken { path: self.path.clone(), reason: reason.clone() });
        }
        let bytes = fs::read(&self.path).map_err(|source| StoreError::Io { path: self.path.clone(), step: "read", source })?;
        if bytes.len() as u64 != state.len {
            return Err(StoreError::Changed { path: self.path.clone(), expected: state.len, actual: bytes.len() as u64 });
        }
        let kept = records(&self.path, &bytes)?;
        if kept.len() != state.entries {
            return Err(StoreError::Changed { path: self.path.clone(), expected: state.len, actual: bytes.len() as u64 });
        }
        Ok(kept.into_iter().map(<[u8]>::to_vec).collect())
    }

    fn append_checked(&self, entry: &[u8]) -> Result<(), StoreError> {
        if entry.is_empty() || entry.len() > STORE_RECORD_LIMIT {
            return Err(StoreError::Record { path: self.path.clone(), offset: self.lock().len, length: entry.len() as u64 });
        }
        let mut state = self.lock();
        if let Some(reason) = &state.broken {
            return Err(StoreError::Broken { path: self.path.clone(), reason: reason.clone() });
        }
        let actual = fs::metadata(&self.path).map_err(|source| StoreError::Io { path: self.path.clone(), step: "inspect", source })?.len();
        if actual != state.len {
            return Err(StoreError::Changed { path: self.path.clone(), expected: state.len, actual });
        }
        let record = record(entry);
        let written = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new().append(true).open(&self.path)?;
            file.write_all(&record)?;
            file.sync_all()
        })();
        match written {
            Ok(()) => {
                state.len += record.len() as u64;
                state.entries += 1;
                Ok(())
            }
            Err(error) => match rollback(&self.path, state.len) {
                Ok(()) => Err(StoreError::Io { path: self.path.clone(), step: "append and flush", source: error }),
                Err(reason) => {
                    state.broken = Some(reason.clone());
                    Err(StoreError::Broken { path: self.path.clone(), reason })
                }
            },
        }
    }
}

impl Journal for FileJournal {
    fn read_all(&self) -> Result<Vec<Vec<u8>>, String> {
        self.read().map_err(|error| error.to_string())
    }

    fn append(&self, entry: &[u8]) -> Result<(), String> {
        FileJournal::append(self, entry).map_err(|error| error.to_string())
    }
}

impl std::fmt::Debug for FileJournal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileJournal").field("path", &self.path).field("entries", &self.entries()).finish()
    }
}

/// Write the header of a missing or empty file and make the name durable.
fn create(path: &Path) -> Result<(), StoreError> {
    let io = |step: &'static str| {
        let path = path.to_owned();
        move |source| StoreError::Io { path, step, source }
    };
    let mut file = OpenOptions::new().append(true).create(true).open(path).map_err(io("create"))?;
    file.write_all(STORE_MAGIC).map_err(io("write the header"))?;
    file.sync_all().map_err(io("flush the header"))?;
    // The file's bytes are durable; syncing the directory makes the new name durable too. Not
    // every file system lets a directory be opened for sync, so a refusal here is not fatal: the
    // data is already flushed and the next append would fail loudly if the name were lost.
    if let Some(parent) = path.parent()
        && let Ok(directory) = fs::File::open(if parent.as_os_str().is_empty() { Path::new(".") } else { parent })
    {
        let _ = directory.sync_all();
    }
    Ok(())
}

/// Put the file back at `len` after a failed append. Returns why the rollback itself failed.
fn rollback(path: &Path, len: u64) -> Result<(), String> {
    let result = (|| -> std::io::Result<()> {
        let file = OpenOptions::new().write(true).open(path)?;
        file.set_len(len)?;
        file.sync_all()
    })();
    result.map_err(|error| format!("rolling back to {len} bytes failed: {error}"))
}

/// Encode one record: the little-endian length, then the bytes.
fn record(entry: &[u8]) -> Vec<u8> {
    let mut record = Vec::with_capacity(LENGTH_BYTES + entry.len());
    record.extend_from_slice(&(entry.len() as u32).to_le_bytes());
    record.extend_from_slice(entry);
    record
}

/// Every complete record of `bytes`, or why the file is not a contiguous store.
fn records<'a>(path: &Path, bytes: &'a [u8]) -> Result<Vec<&'a [u8]>, StoreError> {
    if bytes.len() < STORE_MAGIC.len() || &bytes[..STORE_MAGIC.len()] != STORE_MAGIC {
        return Err(StoreError::Header { path: path.to_owned() });
    }
    let mut rest = &bytes[STORE_MAGIC.len()..];
    let mut offset = STORE_MAGIC.len() as u64;
    let mut kept = Vec::new();
    while !rest.is_empty() {
        if rest.len() < LENGTH_BYTES {
            return Err(StoreError::TornTail { path: path.to_owned(), offset, kept: kept.len() });
        }
        let length = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
        if length == 0 || length > STORE_RECORD_LIMIT {
            return Err(StoreError::Record { path: path.to_owned(), offset, length: length as u64 });
        }
        if rest.len() < LENGTH_BYTES + length {
            return Err(StoreError::TornTail { path: path.to_owned(), offset, kept: kept.len() });
        }
        kept.push(&rest[LENGTH_BYTES..LENGTH_BYTES + length]);
        rest = &rest[LENGTH_BYTES + length..];
        offset += (LENGTH_BYTES + length) as u64;
    }
    Ok(kept)
}
