//! One room: the authoritative drawing, its version and the answers a retry is served from.
//!
//! The room is the only writer. A request names one command payload; the room hands it to its
//! [`Executor`], assigns the next version to the change set the command produced and keeps that
//! answer in its [`RetryWindow`]. A repeated request with the same identifier is answered from the
//! window and the command does not run again (ADR 0003), so a reconnect cannot apply an operation
//! twice. The executor is the only part that knows commands: the room owns order, versions,
//! snapshots and presence, and never reads a frame or a socket.

use std::collections::BTreeMap;

use cadcraft_collab::{Change, VisibleAreaIndex, VisibleAreaPage, apply};
use cadcraft_collab_client::{Participant, Presence, Role, SnapshotChunk, split_snapshot};
use cadcraft_doc::geom::Bounds2;
use cadcraft_doc::{Drawing, Handle, Space};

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
    /// One command would have changed more entities than the room admits; the drawing was put
    /// back and the command never happened. A client splits the work or the host raises its cap.
    #[error("this operation changes {entities} entities, above the room's {limit} per operation")]
    TooLarge {
        /// The entities the command would have created, replaced or deleted.
        entities: usize,
        /// The room's cap, from [`RoomLimits`].
        limit: usize,
    },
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

/// The most entities one command may create, replace or delete unless a host says otherwise.
///
/// A change set of twelve thousand entities is a working batch (TASK.md §8), so the default leaves
/// it room; the cap is the guard against a command that would put an unbounded set on the wire, and
/// a host with smaller budgets lowers it through [`RoomLimits`].
pub const MAX_ENTITIES_PER_OPERATION: usize = 100_000;

/// What one room admits, beyond the protocol itself.
///
/// The cap is checked after the executor returns, and the room then restores its own drawing; an
/// executor that keeps side effects of its own must not carry them past a refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomLimits {
    /// The most entities one command may create, replace or delete.
    pub max_entities_per_operation: usize,
}

impl Default for RoomLimits {
    fn default() -> Self {
        RoomLimits { max_entities_per_operation: MAX_ENTITIES_PER_OPERATION }
    }
}

/// One page of a space's visible area, tied to the version it was indexed at.
///
/// A cursor is only meaningful within one version: any change can move an entity in the draw
/// order, so a caller that sees a new `version` starts again at zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisiblePage {
    /// The room version the page was indexed at.
    pub version: u64,
    /// The entity handles whose boxes meet the area, in draw order.
    pub handles: Vec<Handle>,
    /// How many candidates the area has in this space.
    pub matches: usize,
    /// The cursor after this page; `None` on the last one.
    pub next: Option<usize>,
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
    limits: RoomLimits,
    /// The visible-area index of one space at one version, rebuilt when either moves.
    index: Option<(Space, u64, VisibleAreaIndex)>,
}

impl Room {
    /// A room whose authoritative drawing is `drawing`, at version zero.
    pub fn new(drawing: Drawing, executor: impl Executor + 'static) -> Self {
        Room::with_window(drawing, executor, RetryWindow::default())
    }

    /// A room with a chosen retry window, for a deployment that sizes it or a test that has to
    /// watch an old answer leave.
    pub fn with_window(drawing: Drawing, executor: impl Executor + 'static, window: RetryWindow) -> Self {
        Room::with_limits(drawing, executor, window, RoomLimits::default())
    }

    /// A room with chosen retry window and limits, for a deployment that sizes them or a test
    /// that has to watch one refuse.
    pub fn with_limits(drawing: Drawing, executor: impl Executor + 'static, window: RetryWindow, limits: RoomLimits) -> Self {
        Room {
            drawing,
            version: 0,
            executor: Box::new(executor),
            window,
            journal: Journal::default(),
            peers: BTreeMap::new(),
            presence: Presence::default(),
            limits,
            index: None,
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

    /// What the authoritative drawing holds that CADCraft does not model: raw records of unknown
    /// types (proxies among them), records the reader could not place and what it left coarse.
    ///
    /// A join hands the drawing to a newcomer and a commit writes it, so both carry the list
    /// ([`cadcraft_doc::Drawing::unsupported`]) and neither hides an object the user cannot edit
    /// (TASK.md §6). The list moves with the drawing: a change set that brings in a raw record
    /// counts on the next call.
    pub fn unsupported(&self) -> cadcraft_doc::Unsupported {
        self.drawing.unsupported()
    }

    /// One page of the entities whose boxes meet `area` in `space`, for a peer that draws a
    /// viewport at a time instead of joining the whole space (TASK.md §7 big drawings).
    ///
    /// The index of one space at one version is kept: paging through a viewport measures the
    /// drawing once, and any change (a new `version`) rebuilds it, because a cursor means nothing
    /// across draw orders. The page is candidates in draw order, as [`VisibleAreaIndex`] gives
    /// them; the caller runs its own exact test. The wire message is the host's, like the snapshot
    /// chunks — this is the room's half of it.
    pub fn visible_area(&mut self, space: &Space, area: &Bounds2, after: usize, cap: usize) -> VisiblePage {
        let version = self.version;
        let fresh = match &self.index {
            Some((held, held_version, _)) => held != space || *held_version != version,
            None => true,
        };
        if fresh {
            self.index = Some((space.clone(), version, VisibleAreaIndex::build(&self.drawing, space)));
        }
        let page = match &self.index {
            Some((_, _, index)) => index.page(area, after, cap),
            None => VisibleAreaPage { handles: Vec::new(), matches: 0, next: None },
        };
        VisiblePage { version, handles: page.handles, matches: page.matches, next: page.next }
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
        // The room takes a copy before the executor runs: a store clones chunk pointers, so an
        // unchanged chunk costs a pointer, and a change set over the cap can be put back whole.
        let before = self.drawing.clone();
        let changes = match self.executor.execute(&mut self.drawing, payload) {
            Ok(changes) => changes,
            Err(reason) => return Err(Refusal { id: id.to_owned(), reason: RefusalReason::Refused(reason) }),
        };
        let entities = entities_touched(&changes);
        if entities > self.limits.max_entities_per_operation {
            self.drawing = before;
            return Err(Refusal { id: id.to_owned(), reason: RefusalReason::TooLarge { entities, limit: self.limits.max_entities_per_operation } });
        }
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

/// How many entities a change set creates, replaces or deletes.
///
/// A block definition carries its objects inside one change, so its entities count too; a move in
/// the draw order or a table edit names no entity and costs nothing here.
fn entities_touched(changes: &[Change]) -> usize {
    changes.iter().fold(0usize, |total, change| {
        let entities = match change {
            Change::EntityCreate { .. } | Change::EntityReplace { .. } | Change::EntityDelete { .. } => 1,
            Change::BlockCreate { entities, .. } => entities.len(),
            _ => 0,
        };
        total.saturating_add(entities)
    })
}
