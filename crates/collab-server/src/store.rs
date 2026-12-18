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

use craft_live_relay::{Envelope, Journal};

use crate::metrics::Counters;

/// The bytes a store file starts with. A file that does not begin with them is not this store.
pub const STORE_MAGIC: &[u8; 8] = b"CADCJRN1";

/// The bytes a snapshot file starts with. The journal beside it holds only the records after the
/// snapshot's version, so the pair is the whole history.
pub const SNAPSHOT_MAGIC: &[u8; 8] = b"CADCSNP1";

/// The largest record the store accepts. A length field above it is a corrupt file, not a record:
/// one relay envelope carries one change set, far below this bound.
pub const STORE_RECORD_LIMIT: usize = 64 * 1024 * 1024;

/// Bytes of the little-endian length that precedes every record.
const LENGTH_BYTES: usize = 4;

/// Bytes before the snapshot payload: magic, version, sequence and its length, all 64-bit.
const SNAPSHOT_HEADER: usize = STORE_MAGIC.len() + 3 * 8;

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
    /// A record that validated as a length-prefixed entry is not a relay envelope, so its version
    /// cannot be read and the journal cannot be split at a snapshot.
    #[error("store {path}: a record is not a relay envelope: {reason}")]
    Envelope {
        /// The store file.
        path: PathBuf,
        /// What the envelope layer reported.
        reason: String,
    },
    /// The first record kept after compaction is not the version after the snapshot: replaying the
    /// pair would skip a version, so the snapshot does not belong to this journal.
    #[error("store {path}: snapshot at version {through} but the first kept record is {got}")]
    SnapshotGap {
        /// The store file.
        path: PathBuf,
        /// The version the snapshot covers.
        through: u64,
        /// The version of the first kept record.
        got: u64,
    },
    /// The snapshot file is not the header and payload this store writes.
    #[error("store {path}: the snapshot is not readable: {reason}")]
    Snapshot {
        /// The snapshot file.
        path: PathBuf,
        /// Why it was refused.
        reason: String,
    },
}

/// The drawing a host serialised at the version the journal was truncated to.
///
/// The bytes are the host's format (DXF in the application); the store keeps them opaque, so the
/// adapter never depends on a file format. `sequence` is the journal's durable counter at the same
/// point, which is the room's version while the relay is healthy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredSnapshot {
    /// The room version the drawing shows.
    pub version: u64,
    /// The sequence the journal reached there.
    pub sequence: u64,
    /// The serialised drawing, in the host's format.
    pub bytes: Vec<u8>,
}

/// What one compaction did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Compacted {
    /// Records dropped from the front of the journal.
    pub dropped: usize,
    /// Records kept after the snapshot.
    pub kept: usize,
    /// The journal's durable length afterwards, header included.
    pub bytes: u64,
}

/// When a host compacts on its own: a byte ceiling and a version time to live.
///
/// Both are journal state, not wall-clock time, so a deployment decides the beat: a scrape, an
/// idle tick or every N accepted commands. Exceeding either is a signal to call
/// [`compact`](crate::compact), which writes the relay's checkpoint and truncates the journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retention {
    /// Compact when the journal file is larger than this, header included.
    pub max_bytes: u64,
    /// Compact when the journal holds more versions than this.
    pub max_versions: u64,
}

impl Retention {
    /// The two ceilings.
    pub fn new(max_bytes: u64, max_versions: u64) -> Self {
        Retention { max_bytes, max_versions }
    }

    /// Whether a journal of `bytes` and `versions` is over either ceiling.
    pub fn exceeded_by(&self, bytes: u64, versions: u64) -> bool {
        bytes > self.max_bytes || versions > self.max_versions
    }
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
                    counters.journal_versions(store.entries() as u64);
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

    /// The sidecar that holds the snapshot the journal was truncated to.
    pub fn snapshot_path(&self) -> PathBuf {
        self.path.with_extension("snapshot")
    }

    /// Whether the journal is over either ceiling of `retention`.
    pub fn exceeds(&self, retention: Retention) -> bool {
        let state = self.lock();
        retention.exceeded_by(state.len, state.entries as u64)
    }

    /// Write the snapshot beside the journal, atomically: a reader sees the old file or the new
    /// one, never a half-written header.
    pub fn write_snapshot(&self, snapshot: &StoredSnapshot) -> Result<(), StoreError> {
        let path = self.snapshot_path();
        if snapshot.bytes.is_empty() || snapshot.bytes.len() > STORE_RECORD_LIMIT {
            return Err(StoreError::Snapshot { path, reason: format!("the payload is {} bytes", snapshot.bytes.len()) });
        }
        let mut bytes = Vec::with_capacity(SNAPSHOT_HEADER + snapshot.bytes.len());
        bytes.extend_from_slice(SNAPSHOT_MAGIC);
        bytes.extend_from_slice(&snapshot.version.to_le_bytes());
        bytes.extend_from_slice(&snapshot.sequence.to_le_bytes());
        bytes.extend_from_slice(&(snapshot.bytes.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&snapshot.bytes);
        replace(&path, &bytes)
    }

    /// The snapshot beside the journal, or `None` when the host has not written one.
    pub fn read_snapshot(&self) -> Result<Option<StoredSnapshot>, StoreError> {
        let path = self.snapshot_path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(StoreError::Io { path, step: "read the snapshot", source }),
        };
        if bytes.len() < SNAPSHOT_HEADER || &bytes[..STORE_MAGIC.len()] != SNAPSHOT_MAGIC {
            return Err(StoreError::Snapshot { path, reason: "the header is missing or foreign".to_owned() });
        }
        let field = |at: usize| {
            u64::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3], bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]])
        };
        let version = field(STORE_MAGIC.len());
        let sequence = field(STORE_MAGIC.len() + 8);
        let expected = field(STORE_MAGIC.len() + 16);
        let start = SNAPSHOT_HEADER;
        if expected == 0 || expected > STORE_RECORD_LIMIT as u64 || bytes.len() as u64 != start as u64 + expected {
            return Err(StoreError::Snapshot { path, reason: format!("it claims {expected} payload bytes") });
        }
        Ok(Some(StoredSnapshot { version, sequence, bytes: bytes[start..].to_vec() }))
    }

    /// Drop the records up to `through` (the snapshot's version) and keep the tail after it.
    ///
    /// The file is rewritten beside itself and renamed over the old one, so an interrupted
    /// compaction leaves the previous journal intact. The first kept record must be the version
    /// after the snapshot, or the pair would skip a commit and a restore refuses it. A record that
    /// no longer decodes as a relay envelope is refused before anything is written.
    pub fn compact(&self, through: u64) -> Result<Compacted, StoreError> {
        let mut state = self.lock();
        if let Some(reason) = &state.broken {
            return Err(StoreError::Broken { path: self.path.clone(), reason: reason.clone() });
        }
        let bytes = fs::read(&self.path).map_err(|source| StoreError::Io { path: self.path.clone(), step: "read", source })?;
        if bytes.len() as u64 != state.len {
            return Err(StoreError::Changed { path: self.path.clone(), expected: state.len, actual: bytes.len() as u64 });
        }
        let records = records(&self.path, &bytes)?;
        let mut kept: Vec<&[u8]> = Vec::new();
        let mut dropped = 0usize;
        for record in records.iter().copied() {
            let envelope = Envelope::decode(record).map_err(|error| StoreError::Envelope { path: self.path.clone(), reason: error.to_string() })?;
            if envelope.sequence.0 > through {
                kept.push(record);
            } else {
                dropped += 1;
            }
        }
        if let Some(first) = kept.first()
            && let Ok(envelope) = Envelope::decode(first)
            && envelope.sequence.0 != through.saturating_add(1)
        {
            return Err(StoreError::SnapshotGap { path: self.path.clone(), through, got: envelope.sequence.0 });
        }
        let mut rewritten = Vec::with_capacity(bytes.len());
        rewritten.extend_from_slice(STORE_MAGIC);
        for &kept_record in &kept {
            rewritten.extend_from_slice(&record(kept_record));
        }
        replace(&self.path, &rewritten)?;
        state.len = rewritten.len() as u64;
        state.entries = kept.len();
        let compacted = Compacted { dropped, kept: kept.len(), bytes: state.len };
        if let Some(counters) = &self.counters {
            counters.compacted(state.len, state.entries as u64);
        }
        Ok(compacted)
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
            let state = self.lock();
            counters.journal_bytes(state.len);
            counters.journal_versions(state.entries as u64);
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

/// Replace `path` with `bytes` atomically: write a sibling, flush it, rename it over the target
/// and flush the directory. An interrupted compaction leaves the old file in place.
fn replace(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let temporary = path.with_file_name(format!(".{}.tmp", path.file_name().and_then(|name| name.to_str()).unwrap_or("store")));
    let written = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new().write(true).create(true).truncate(true).open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if let Err(source) = written {
        let _ = fs::remove_file(&temporary);
        return Err(StoreError::Io { path: path.to_owned(), step: "write the replacement", source });
    }
    if let Err(source) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(StoreError::Io { path: path.to_owned(), step: "rename the replacement", source });
    }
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
