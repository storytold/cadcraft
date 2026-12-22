//! The versions a room committed, kept for a restart and for a replica that only missed the tail.
//!
//! The retry window (ADR 0003) answers a repeated request; the journal answers a replica that is
//! behind. A client whose version is older than the room's head has two ways back: a full
//! [`Snapshot`](crate::Snapshot), or the change sets of the versions it missed. The journal holds
//! the second, bounded to the tail a reconnect can plausibly need. A restart joins the two: a
//! checkpoint written at some version, then the journal entries committed after it
//! ([`Room::restore`](crate::Room::restore)).
//!
//! The journal is server state and never goes on the wire by itself: [`Entry`] is what a host
//! writes to its store, and [`Journal::since`] is what answers a catch-up with the same `Change`
//! sets the replicas applied. Writing the bytes, the file format and the checkpoint schedule stay
//! with the host; the DXF snapshot is built from [`Snapshot`](crate::Snapshot) outside the room.

use std::collections::VecDeque;

use cadcraft_collab::Change;
use serde::{Deserialize, Serialize};

/// How many committed versions the default journal keeps, the same bound as the retry window.
pub const DEFAULT_JOURNAL: usize = 10_000;

/// One committed version: the version the room reached and the change set it produced.
///
/// This is the unit a host persists (as JSON or through its own store) and the unit a replay
/// applies. The change set is the same one the replicas received, so a restore does not depend on
/// the executor running the commands again: a command that depends on its order of arrival cannot
/// land twice.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// The version the room reached with this change set.
    pub version: u64,
    /// The change set from the previous version to this one.
    pub changes: Vec<Change>,
}

/// Why a journal could not answer a catch-up or a restore.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReplayError {
    /// The journal no longer holds the versions between the requested one and its first entry,
    /// or the requested version is ahead of the room: a snapshot is needed.
    #[error("the journal cannot continue from version {got}: it starts at {expected}")]
    Gap {
        /// The earliest version the journal can continue from, or the room's head when the
        /// requested version is ahead of it.
        expected: u64,
        /// The version the caller asked to continue from.
        got: u64,
    },
    /// A stored change set does not apply to the checkpoint it follows.
    #[error("version {version} does not apply: {reason}")]
    Apply {
        /// The version whose change set was refused.
        version: u64,
        /// What the apply layer reported.
        reason: String,
    },
}

/// The committed versions a room still holds, oldest first.
#[derive(Clone, Debug)]
pub struct Journal {
    head: u64,
    max: usize,
    entries: VecDeque<Entry>,
}

impl Default for Journal {
    fn default() -> Self {
        Journal::new(DEFAULT_JOURNAL)
    }
}

impl Journal {
    /// A journal holding at most `max` versions; a capacity of zero still holds the last one, so a
    /// catch-up that follows a commit is never refused by its own entry.
    pub fn new(max: usize) -> Self {
        Journal { head: 0, max: max.max(1), entries: VecDeque::new() }
    }

    /// The version the room has reached, as the journal last saw it.
    pub fn head(&self) -> u64 {
        self.head
    }

    /// The earliest version a catch-up can continue from: one before the oldest entry it holds.
    pub fn base(&self) -> u64 {
        self.entries.front().map_or(self.head.saturating_add(1), |entry| entry.version.saturating_sub(1))
    }

    /// How many committed versions the journal still holds.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the journal holds no committed version.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Continue the journal from a checkpoint at `version`: the tail is dropped, because the
    /// checkpoint already holds everything up to it.
    pub fn restore(&mut self, version: u64) {
        self.head = version;
        self.entries.clear();
    }

    /// Keep one committed version. Only the next version is accepted, so a retry answered from the
    /// window, a refused request and a buggy caller that replays an old version add nothing.
    /// Returns whether the entry was kept.
    pub fn record(&mut self, version: u64, changes: &[Change]) -> bool {
        let expected = self.head.saturating_add(1);
        if version != expected {
            return false;
        }
        self.entries.push_back(Entry { version, changes: changes.to_vec() });
        self.head = version;
        while self.entries.len() > self.max {
            self.entries.pop_front();
        }
        true
    }

    /// The change sets committed after `version`, in order, for a replica catching up.
    ///
    /// `Ok` with an empty vector means the replica is at the head. A version older than
    /// [`Journal::base`] (or ahead of the head) is a [`ReplayError::Gap`]: the caller needs a
    /// snapshot, exactly as a version gap in the driver does.
    pub fn since(&self, version: u64) -> Result<Vec<Change>, ReplayError> {
        if version == self.head {
            return Ok(Vec::new());
        }
        if version > self.head {
            return Err(ReplayError::Gap { expected: self.head, got: version });
        }
        if version < self.base() {
            return Err(ReplayError::Gap { expected: self.base(), got: version });
        }
        let mut changes = Vec::new();
        for entry in self.entries.iter().filter(|entry| entry.version > version) {
            changes.extend(entry.changes.iter().cloned());
        }
        Ok(changes)
    }

    /// The entries committed after `version`, for a host that persists them and for a replay.
    ///
    /// Unlike [`Journal::since`], this keeps the versions: a store appends one record per version
    /// and a restore checks that the records are contiguous.
    pub fn entries_since(&self, version: u64) -> Result<Vec<Entry>, ReplayError> {
        if version == self.head {
            return Ok(Vec::new());
        }
        if version > self.head {
            return Err(ReplayError::Gap { expected: self.head, got: version });
        }
        if version < self.base() {
            return Err(ReplayError::Gap { expected: self.base(), got: version });
        }
        Ok(self.entries.iter().filter(|entry| entry.version > version).cloned().collect())
    }

    /// Every entry the journal holds, oldest first.
    pub fn entries(&self) -> Vec<Entry> {
        self.entries.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_next_version_is_recorded() {
        let mut journal = Journal::new(2);
        assert!(journal.record(1, &[]));
        assert!(!journal.record(1, &[]), "a retry adds nothing");
        assert!(!journal.record(3, &[]), "a gap is the caller's bug, not a submission");
        assert_eq!((journal.head(), journal.len()), (1, 1));
    }

    #[test]
    fn the_oldest_entry_leaves_and_a_lost_tail_asks_for_a_snapshot() {
        let mut journal = Journal::new(2);
        journal.record(1, &[]);
        journal.record(2, &[]);
        journal.record(3, &[]);
        assert_eq!((journal.len(), journal.base()), (2, 1));
        assert_eq!(journal.since(0), Err(ReplayError::Gap { expected: 1, got: 0 }));
        assert_eq!(journal.since(2).map(|changes| changes.len()), Ok(0));
    }

    #[test]
    fn a_restore_drops_the_tail() {
        let mut journal = Journal::new(4);
        journal.record(1, &[]);
        journal.restore(7);
        assert_eq!((journal.head(), journal.len(), journal.base()), (7, 0, 8));
    }
}
