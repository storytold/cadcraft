//! One room: the authoritative drawing, its version and the answers a retry is served from.
//!
//! The room is the only writer. A request names one command payload; the room hands it to its
//! [`Executor`], assigns the next version to the change set the command produced and keeps that
//! answer in its [`RetryWindow`]. A repeated request with the same identifier is answered from the
//! window and the command does not run again (ADR 0003), so a reconnect cannot apply an operation
//! twice. The executor is the only part that knows commands: the room owns order, versions,
//! snapshots and presence, and never reads a frame or a socket.

use std::collections::BTreeMap;

use cadcraft_collab::{Change, apply};
use cadcraft_collab_client::{Participant, Presence, Role, SnapshotChunk, split_snapshot};
use cadcraft_doc::Drawing;

use crate::journal::{Entry, Journal, ReplayError};
use crate::window::RetryWindow;

/// Who a connection is: the actor and window the host resolved from the session credential, and
/// the role the host stamped on it. A role is never taken from a request body (ADR 0008).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    /// The account behind the connection.
    pub actor: String,
    /// Which window of that account; two windows are two participants (RFC-0020 §13.6).
    pub window: String,
    /// What this participant may do, as the host resolved it.
    pub role: Role,
}

impl Peer {
    /// A participant the host admitted with `role`.
    pub fn new(actor: impl Into<String>, window: impl Into<String>, role: Role) -> Self {
        Peer { actor: actor.into(), window: window.into(), role }
    }

    /// The key a room and a network keep this participant under.
    pub(crate) fn key(&self) -> (String, String) {
        (self.actor.clone(), self.window.clone())
    }
}

/// Why the room did not accept a request or a presence answer.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RefusalReason {
    /// The peer left, or never joined this room.
    #[error("this participant is not in the session")]
    NotInSession,
    /// A viewer may read and watch, never write; the host enforces the same rule.
    #[error("this participant may view the drawing, not change it")]
    Forbidden,
    /// The command layer refused the payload, and the drawing was left as it was.
    #[error("{0}")]
    Refused(String),
}

/// A refused request, with the identifier the client keeps in its outbox until it is dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// The request the room refused.
    pub id: String,
    /// Why it was refused.
    pub reason: RefusalReason,
}

/// What a request changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// The version the authoritative drawing reached with this answer.
    pub version: u64,
    /// The change set between the drawing before the command and the drawing after it.
    pub changes: Vec<Change>,
    /// Whether the answer came from a repeated request instead of a fresh execution.
    pub replayed: bool,
}

/// The room's drawing at one version, as a joining or resynchronising replica receives it.
///
/// The snapshot is the whole drawing in memory; writing it as DXF/DWG belongs to the host, which
/// is the only side that knows a file format. [`Snapshot::chunks`] splits those serialized bytes
/// into the 512 KiB pieces a join posts, so a large drawing does not travel as one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// The version the drawing had when the snapshot was taken.
    pub version: u64,
    /// The authoritative drawing.
    pub drawing: Drawing,
}

impl Snapshot {
    /// Split the snapshot into the 512 KiB chunks a joining peer receives.
    ///
    /// `write` serialises the drawing in the host's format and runs after the room is unlocked
    /// (the snapshot is a clone). The joining side assembles the chunks and opens at `version`;
    /// nothing here reads a file format.
    pub fn chunks(&self, write: impl FnOnce(&Drawing) -> Vec<u8>) -> Vec<SnapshotChunk> {
        split_snapshot(self.version, &write(&self.drawing))
    }
}

/// Runs one command payload against the authoritative drawing.
///
/// An implementation must leave `drawing` as it found it when it returns an error: the room has no
/// private copy to roll back to, and a half-run command would keep a version that never happened.
/// On success it returns the change set between the drawing before and after the command, which is
/// what the replicas apply.
pub trait Executor: Send {
    /// Run `payload` on `drawing` and answer with the change set it produced.
    fn execute(&mut self, drawing: &mut Drawing, payload: &str) -> Result<Vec<Change>, String>;
}

impl<F> Executor for F
where
    F: FnMut(&mut Drawing, &str) -> Result<Vec<Change>, String> + Send,
{
    fn execute(&mut self, drawing: &mut Drawing, payload: &str) -> Result<Vec<Change>, String> {
        self(drawing, payload)
    }
}

/// The authoritative drawing, its version, the admitted participants and the retry window.
pub struct Room {
    drawing: Drawing,
    version: u64,
    executor: Box<dyn Executor>,
    window: RetryWindow,
    journal: Journal,
    peers: BTreeMap<(String, String), Peer>,
    presence: Presence,
}

impl Room {
    /// A room whose authoritative drawing is `drawing`, at version zero.
    pub fn new(drawing: Drawing, executor: impl Executor + 'static) -> Self {
        Room::with_window(drawing, executor, RetryWindow::default())
    }

    /// A room with a chosen retry window, for a deployment that sizes it or a test that has to
    /// watch an old answer leave.
    pub fn with_window(drawing: Drawing, executor: impl Executor + 'static, window: RetryWindow) -> Self {
        Room {
            drawing,
            version: 0,
            executor: Box::new(executor),
            window,
            journal: Journal::default(),
            peers: BTreeMap::new(),
            presence: Presence::default(),
        }
    }

    /// A room restored from `snapshot`; its retry window starts empty, as a restart without a
    /// journal does.
    pub fn from_snapshot(snapshot: Snapshot, executor: impl Executor + 'static) -> Self {
        let mut room = Room::new(snapshot.drawing, executor);
        room.version = snapshot.version;
        room
    }

    /// A room restored from `snapshot` and the journal entries committed after it.
    ///
    /// This is a restart that kept the checkpoint and the tail: the drawing and the version come
    /// back without running a command again, because the journal stores the change sets the room
    /// produced. An entry older than the checkpoint is skipped (the checkpoint already holds it);
    /// the first one after it must be the next version, or the caller needs a different checkpoint.
    pub fn restore(snapshot: Snapshot, journal: &[Entry], executor: impl Executor + 'static) -> Result<Self, ReplayError> {
        let mut room = Room::from_snapshot(snapshot, executor);
        room.journal.restore(room.version);
        let checkpoint_version = room.version;
        for entry in journal.iter().filter(|entry| entry.version > checkpoint_version) {
            let expected = room.version.saturating_add(1);
            if entry.version != expected {
                return Err(ReplayError::Gap { expected, got: entry.version });
            }
            apply(&mut room.drawing, &entry.changes).map_err(|error| ReplayError::Apply { version: entry.version, reason: error.to_string() })?;
            room.version = entry.version;
            room.journal.record(entry.version, &entry.changes);
        }
        Ok(room)
    }

    /// The authoritative drawing.
    pub fn drawing(&self) -> &Drawing {
        &self.drawing
    }

    /// The version the authoritative drawing shows.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The drawing and its version, for a joining or resynchronising replica.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot { version: self.version, drawing: self.drawing.clone() }
    }

    /// Admit `peer` and hand it the snapshot it starts from. Joining moves no version and does not
    /// touch presence: the newcomer announces its view, and the room fans out the current one.
    pub fn join(&mut self, peer: Peer) -> Snapshot {
        self.peers.insert(peer.key(), peer);
        self.snapshot()
    }

    /// A window left: its role and presence go; its answers stay in the retry window only as long
    /// as it holds them, because a reconnect under the same actor may resend the same request id.
    pub fn leave(&mut self, actor: &str, window: &str) -> bool {
        let removed = self.peers.remove(&(actor.to_owned(), window.to_owned())).is_some();
        self.presence.remove(actor, window);
        removed
    }

    /// The role the host admitted `actor`'s `window` with, when it is still in the room.
    pub fn role(&self, actor: &str, window: &str) -> Option<Role> {
        self.peers.get(&(actor.to_owned(), window.to_owned())).map(|peer| peer.role)
    }

    /// Whether `actor`'s `window` is still in the room.
    pub fn is_member(&self, actor: &str, window: &str) -> bool {
        self.peers.contains_key(&(actor.to_owned(), window.to_owned()))
    }

    /// Apply one request for `peer` and answer with the version it produced.
    ///
    /// A request the window already holds is answered again without running the command; a viewer
    /// is refused before the executor runs; an executor error leaves the version and the drawing
    /// where they were (the executor's contract).
    pub fn submit(&mut self, peer: &Peer, id: &str, payload: &str) -> Result<Answer, Refusal> {
        let member = match self.peers.get(&peer.key()) {
            Some(member) => member,
            None => return Err(Refusal { id: id.to_owned(), reason: RefusalReason::NotInSession }),
        };
        if !member.role.may_write() {
            return Err(Refusal { id: id.to_owned(), reason: RefusalReason::Forbidden });
        }
        if let Some((version, changes)) = self.window.held(&member.actor, id) {
            return Ok(Answer { version, changes, replayed: true });
        }
        let changes = match self.executor.execute(&mut self.drawing, payload) {
            Ok(changes) => changes,
            Err(reason) => return Err(Refusal { id: id.to_owned(), reason: RefusalReason::Refused(reason) }),
        };
        self.version = self.version.saturating_add(1);
        // The room's journal is written under the same lock the version moves under: a commit and
        // its record cannot part. Writing the record to a store is the host's job, outside.
        self.journal.record(self.version, &changes);
        self.window.remember(&member.actor, id, self.version, &changes);
        Ok(Answer { version: self.version, changes, replayed: false })
    }

    /// Take one presence answer from `peer`, stamp the role the host resolved and keep it.
    ///
    /// The actor and window always come from the admitted peer, never from the payload, so one
    /// connection cannot announce another participant's cursor. Returns the stamped answer for the
    /// network to fan out to the other windows.
    pub fn announce(&mut self, peer: &Peer, mut participant: Participant, now_ms: u64) -> Result<Participant, RefusalReason> {
        let member = self.peers.get(&peer.key()).ok_or(RefusalReason::NotInSession)?;
        participant.actor = member.actor.clone();
        participant.window = member.window.clone();
        participant.role = member.role;
        self.presence.publish(participant.clone(), now_ms);
        Ok(participant)
    }

    /// The participants whose last answer is younger than the time to live, in a stable order.
    pub fn visible(&self, now_ms: u64) -> Vec<Participant> {
        self.presence.visible(now_ms).cloned().collect()
    }

    /// Drop participants that stopped talking; returns how many went.
    pub fn expire(&mut self, now_ms: u64) -> usize {
        self.presence.expire(now_ms)
    }

    /// How many answers the retry window still holds.
    pub fn held_answers(&self) -> usize {
        self.window.len()
    }

    /// The committed versions and the checkpoint they continue from.
    pub fn journal(&self) -> &Journal {
        &self.journal
    }

    /// The change sets committed after `version`, for a replica catching up without a snapshot.
    ///
    /// The answer is the same stream the replicas applied, so a driver applies it exactly as it
    /// applies a live broadcast. A version the journal no longer reaches is
    /// [`ReplayError::Gap`] and the caller takes a [`Room::snapshot`] instead.
    pub fn since(&self, version: u64) -> Result<Vec<Change>, ReplayError> {
        self.journal.since(version)
    }

    /// The journal entries committed after `version`, for a host's store and for a restart.
    pub fn entries_since(&self, version: u64) -> Result<Vec<Entry>, ReplayError> {
        self.journal.entries_since(version)
    }
}
