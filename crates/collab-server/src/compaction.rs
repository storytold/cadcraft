//! Keeping a store small: the relay's checkpoint beside a journal truncated to it.
//!
//! A deployment cannot append forever, so it compacts on a beat: [`compact`] asks the relay for
//! its [`Checkpoint`](crate::Checkpoint), serialises the drawing with the host's writer, writes it
//! beside the store and drops the journal records the snapshot covers. The remaining tail plus the
//! snapshot are the same history as the full journal; a restart from them reaches the same version.
//!
//! [`retain`] is that beat with a policy: it compacts only when [`Retention`] is exceeded, which is
//! the byte ceiling and the version time to live a host configures. Both write the relay's current
//! head, so a command that committed while the host was serialising stays in the tail and is not
//! lost. The counters the store publishes (`journal_bytes`, `journal_versions`, `compactions`) are
//! the ones the host's `/metrics` scrape shows.

use cadcraft_doc::Drawing;

use crate::live::LiveRelay;
use crate::store::{Compacted, FileJournal, Retention, StoreError, StoredSnapshot};

/// Snapshot the relay's head and truncate `store` to it, keeping the tail after it.
///
/// `write` serialises the drawing in the host's format and runs after the room is unlocked (the
/// checkpoint is a clone). A concurrent command may commit between the checkpoint and the rewrite;
/// its record is after the snapshot version, so [`FileJournal::compact`] keeps it in the tail.
pub fn compact(relay: &LiveRelay, store: &FileJournal, write: impl FnOnce(&Drawing) -> Vec<u8>) -> Result<Compacted, StoreError> {
    let checkpoint = relay.checkpoint();
    store.write_snapshot(&StoredSnapshot { version: checkpoint.version, sequence: checkpoint.sequence, bytes: write(&checkpoint.drawing) })?;
    store.compact(checkpoint.version)
}

/// Compact only when `retention` is exceeded; `None` means the journal is still within it.
pub fn retain(
    relay: &LiveRelay,
    store: &FileJournal,
    retention: Retention,
    write: impl FnOnce(&Drawing) -> Vec<u8>,
) -> Result<Option<Compacted>, StoreError> {
    if !store.exceeds(retention) {
        return Ok(None);
    }
    compact(relay, store, write).map(Some)
}
