//! A snapshot larger than one frame joins in 512 KiB chunks (TASK.md §7 bounds one operation,
//! §8 joins a 10k+ entity drawing), and the joining side assembles it before it resynchronises a
//! replica.
//!
//! The snapshot is the room's whole drawing at one version. Writing it as DXF/DWG belongs to the
//! host, which is the only side that knows a file format, so a chunk here is opaque bytes and a
//! header: the version the snapshot was taken at, the chunk's place and how many there are. The
//! join path is `split_snapshot` on the room side and [`SnapshotAssembly`] on the joining side;
//! the host decodes the assembled bytes into a `Drawing` and hands them to [`LiveRoom::open`].
//!
//! A transfer is strict on purpose: chunks must arrive in order, belong to one snapshot version,
//! agree on the count and respect the limit. A duplicate, a gap or a mixed version is refused
//! before a half-written snapshot can replace a replica and diverge from the room.
//!
//! [`LiveRoom::open`]: crate::LiveRoom::open

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

/// The largest snapshot chunk a join posts: 512 KiB, the same bound the host puts on one frame.
pub const SNAPSHOT_CHUNK_BYTES: usize = 512 * 1024;

/// One piece of a serialized snapshot, as the host puts it on its wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotChunk {
    /// The version the snapshot was taken at; every chunk of one snapshot carries it.
    pub version: u64,
    /// The chunk's zero-based place in the snapshot.
    pub index: u32,
    /// How many chunks the snapshot was split into.
    pub count: u32,
    /// The serialized bytes, never longer than [`SNAPSHOT_CHUNK_BYTES`].
    pub bytes: Vec<u8>,
}

/// A whole serialized snapshot, assembled from its chunks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotBytes {
    /// The version the snapshot was taken at.
    pub version: u64,
    /// The serialized drawing the host decodes.
    pub bytes: Vec<u8>,
}

/// Why a chunk does not fit the snapshot being assembled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SnapshotError {
    /// The chunk is larger than the join limit; the sender must split it further.
    #[error("chunk {index} is {size} bytes, over the {SNAPSHOT_CHUNK_BYTES}-byte join limit")]
    Oversized { index: u32, size: usize },
    /// A chunk of another snapshot version; two drawings never mix in one replica.
    #[error("chunk {index} belongs to snapshot version {got}, not {expected}")]
    Version { index: u32, expected: u64, got: u64 },
    /// The sender announced a different chunk count than the one already agreed.
    #[error("chunk {index} says {got} chunks where {expected} were announced")]
    Count { index: u32, expected: u32, got: u32 },
    /// A chunk arrived out of place: a gap or a duplicate, never a silent overwrite.
    #[error("chunk {got} arrived where chunk {expected} was due")]
    OutOfOrder { expected: u32, got: u32 },
    /// The snapshot is complete and a further chunk names it.
    #[error("chunk {index} arrived after the snapshot's last chunk")]
    Extra { index: u32 },
    /// No chunk was handed in; a snapshot always has at least one.
    #[error("the snapshot has no chunks")]
    Empty,
}

/// Split one serialized snapshot into chunks of at most [`SNAPSHOT_CHUNK_BYTES`].
///
/// An empty snapshot is one empty chunk, so a transfer always has a first and a last chunk and
/// the count is never zero.
pub fn split_snapshot(version: u64, bytes: &[u8]) -> Vec<SnapshotChunk> {
    let pieces: Vec<&[u8]> = if bytes.is_empty() { vec![&[]] } else { bytes.chunks(SNAPSHOT_CHUNK_BYTES).collect() };
    let count = u32::try_from(pieces.len()).unwrap_or(u32::MAX);
    pieces
        .into_iter()
        .enumerate()
        .map(|(index, piece)| SnapshotChunk { version, index: u32::try_from(index).unwrap_or(u32::MAX), count, bytes: piece.to_vec() })
        .collect()
}

/// Assemble the chunks of one snapshot into the bytes the host decodes.
pub fn assemble(chunks: impl IntoIterator<Item = SnapshotChunk>, version: u64) -> Result<SnapshotBytes, SnapshotError> {
    let mut assembly = SnapshotAssembly::new(version);
    let mut assembled = None;
    for chunk in chunks {
        assembled = assembly.push(chunk)?;
    }
    assembled.ok_or(SnapshotError::Empty)
}

/// The joining side of a chunked snapshot: chunks in, one set of bytes out.
pub struct SnapshotAssembly {
    version: u64,
    count: Option<u32>,
    received: u32,
    bytes: Vec<u8>,
    complete: bool,
}

impl SnapshotAssembly {
    /// An assembly for the snapshot taken at `version`.
    pub fn new(version: u64) -> Self {
        SnapshotAssembly { version, count: None, received: 0, bytes: Vec::new(), complete: false }
    }

    /// The version this assembly expects; a chunk of another version is refused.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// How many chunks have been accepted.
    pub fn received(&self) -> u32 {
        self.received
    }

    /// The chunk count, once the first chunk has named it.
    pub fn count(&self) -> Option<u32> {
        self.count
    }

    /// Accept one chunk; the whole snapshot comes back with the last one.
    ///
    /// The order is the sender's promise: `index` must be the next one, so a dropped, repeated or
    /// reordered chunk is an error instead of a silently corrupt drawing.
    pub fn push(&mut self, chunk: SnapshotChunk) -> Result<Option<SnapshotBytes>, SnapshotError> {
        if self.complete {
            return Err(SnapshotError::Extra { index: chunk.index });
        }
        if chunk.version != self.version {
            return Err(SnapshotError::Version { index: chunk.index, expected: self.version, got: chunk.version });
        }
        if chunk.bytes.len() > SNAPSHOT_CHUNK_BYTES {
            return Err(SnapshotError::Oversized { index: chunk.index, size: chunk.bytes.len() });
        }
        if chunk.count == 0 {
            return Err(SnapshotError::Count { index: chunk.index, expected: 1, got: 0 });
        }
        match self.count {
            Some(count) if count != chunk.count => return Err(SnapshotError::Count { index: chunk.index, expected: count, got: chunk.count }),
            Some(_) => {}
            None => self.count = Some(chunk.count),
        }
        if chunk.index != self.received {
            return Err(SnapshotError::OutOfOrder { expected: self.received, got: chunk.index });
        }
        self.bytes.extend_from_slice(&chunk.bytes);
        self.received += 1;
        if self.received == chunk.count {
            self.complete = true;
            return Ok(Some(SnapshotBytes { version: self.version, bytes: std::mem::take(&mut self.bytes) }));
        }
        Ok(None)
    }
}

/// Collects the snapshot chunks a host sends ahead of a join answer.
///
/// One socket carries one snapshot transfer at a time: chunks go into an assembly until the last
/// one completes the snapshot, which waits for the joining client to take it. A chunk of another
/// transfer after completion, or any malformed order, is refused instead of overwriting a
/// complete snapshot.
#[derive(Clone, Default)]
pub struct SnapshotReceiver(Arc<Mutex<ReceiverState>>);

impl std::fmt::Debug for SnapshotReceiver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        f.debug_struct("SnapshotReceiver").field("complete", &state.complete.is_some()).finish()
    }
}

#[derive(Default)]
struct ReceiverState {
    assembly: Option<SnapshotAssembly>,
    complete: Option<SnapshotBytes>,
}

impl SnapshotReceiver {
    /// An empty receiver.
    pub fn new() -> Self {
        SnapshotReceiver::default()
    }

    /// Feed one chunk; a protocol violation is the sender's error, never a silent overwrite.
    pub fn push(&self, chunk: SnapshotChunk) -> Result<(), SnapshotError> {
        let mut state = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.complete.is_some() {
            return Err(SnapshotError::Extra { index: chunk.index });
        }
        let version = chunk.version;
        let assembly = state.assembly.get_or_insert_with(|| SnapshotAssembly::new(version));
        if let Some(snapshot) = assembly.push(chunk)? {
            state.assembly = None;
            state.complete = Some(snapshot);
        }
        Ok(())
    }

    /// Take the completed snapshot, if all its chunks arrived.
    pub fn take(&self) -> Option<SnapshotBytes> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).complete.take()
    }
}

#[cfg(test)]
mod tests {
    use super::{SNAPSHOT_CHUNK_BYTES, SnapshotAssembly, SnapshotChunk, SnapshotError, SnapshotReceiver, assemble, split_snapshot};

    fn snapshot(size: usize) -> Vec<u8> {
        (0..size).map(|index| u8::try_from(index % 251).unwrap_or(0)).collect()
    }

    #[test]
    fn a_snapshot_splits_at_the_limit_and_reassembles_byte_for_byte() {
        let bytes = snapshot(SNAPSHOT_CHUNK_BYTES + 7);
        let chunks = split_snapshot(4, &bytes);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].bytes.len(), SNAPSHOT_CHUNK_BYTES);
        assert_eq!(chunks[1].bytes.len(), 7);
        assert!(chunks.iter().all(|chunk| chunk.version == 4 && chunk.count == 2));
        assert_eq!(chunks[1].index, 1);

        let mut assembly = SnapshotAssembly::new(4);
        assert!(assembly.push(chunks[0].clone()).expect("the first chunk").is_none());
        assert_eq!(assembly.received(), 1);
        assert_eq!(assembly.count(), Some(2));
        let assembled = assembly.push(chunks[1].clone()).expect("the last chunk").expect("the snapshot is complete");
        assert_eq!(assembled.version, 4);
        assert_eq!(assembled.bytes, bytes);
        assert_eq!(assemble(chunks, 4).expect("the chunks assemble"), assembled);
    }

    #[test]
    fn an_empty_snapshot_is_one_empty_chunk() {
        let chunks = split_snapshot(0, &[]);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].count, 1);
        let assembled = assemble(chunks, 0).expect("an empty snapshot assembles");
        assert_eq!(assembled.bytes, Vec::<u8>::new());
    }

    #[test]
    fn an_empty_transfer_is_refused() {
        assert_eq!(assemble(Vec::new(), 1), Err(SnapshotError::Empty));
    }

    #[test]
    fn a_gap_a_duplicate_and_a_mixed_version_are_refused() {
        let chunks = split_snapshot(2, &snapshot(SNAPSHOT_CHUNK_BYTES * 2 + 1));
        assert_eq!(chunks.len(), 3);

        let mut out_of_order = SnapshotAssembly::new(2);
        assert_eq!(out_of_order.push(chunks[1].clone()), Err(SnapshotError::OutOfOrder { expected: 0, got: 1 }));

        let mut duplicate = SnapshotAssembly::new(2);
        duplicate.push(chunks[0].clone()).expect("the first chunk");
        assert_eq!(duplicate.push(chunks[0].clone()), Err(SnapshotError::OutOfOrder { expected: 1, got: 0 }));

        let mut mixed = SnapshotAssembly::new(1);
        assert_eq!(mixed.push(chunks[0].clone()), Err(SnapshotError::Version { index: 0, expected: 1, got: 2 }));
    }

    #[test]
    fn an_oversized_chunk_a_foreign_count_and_a_chunk_after_the_end_are_refused() {
        let mut assembly = SnapshotAssembly::new(3);
        let oversized = SnapshotChunk { version: 3, index: 0, count: 1, bytes: snapshot(SNAPSHOT_CHUNK_BYTES + 1) };
        assert_eq!(assembly.push(oversized), Err(SnapshotError::Oversized { index: 0, size: SNAPSHOT_CHUNK_BYTES + 1 }));

        let first = SnapshotChunk { version: 3, index: 0, count: 2, bytes: vec![1] };
        assert!(assembly.push(first).expect("the first chunk").is_none());
        let second_count = SnapshotChunk { version: 3, index: 1, count: 3, bytes: vec![2] };
        assert_eq!(assembly.push(second_count), Err(SnapshotError::Count { index: 1, expected: 2, got: 3 }));

        let last = SnapshotChunk { version: 3, index: 1, count: 2, bytes: vec![2] };
        assert!(assembly.push(last).expect("the last chunk").is_some());
        let after = SnapshotChunk { version: 3, index: 2, count: 2, bytes: vec![3] };
        assert_eq!(assembly.push(after), Err(SnapshotError::Extra { index: 2 }));
    }

    #[test]
    fn a_receiver_holds_the_snapshot_until_the_last_chunk_and_takes_it_once() {
        let receiver = SnapshotReceiver::new();
        let bytes = snapshot(SNAPSHOT_CHUNK_BYTES + 3);
        let chunks = split_snapshot(7, &bytes);
        receiver.push(chunks[0].clone()).expect("the first chunk fits");
        assert!(receiver.take().is_none(), "an unfinished snapshot is not handed out");
        receiver.push(chunks[1].clone()).expect("the last chunk completes the snapshot");
        assert_eq!(receiver.push(chunks[0].clone()), Err(SnapshotError::Extra { index: 0 }), "a chunk after completion is refused");
        let complete = receiver.take().expect("the assembled snapshot waits");
        assert_eq!((complete.version, complete.bytes), (7, bytes));
        assert!(receiver.take().is_none(), "the snapshot is handed out once");
    }
}
