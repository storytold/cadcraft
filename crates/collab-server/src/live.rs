//! The RFC-0020 live-session contract over one room, on the shared relay backend.
//!
//! `craft-live` (craft-libs#8139) is the vendor-neutral half of a shared session: [`Session`]
//! mints the session, orders structured submissions under opaque scope locks and answers with a
//! persistent sequence; [`Presence`] is an ephemeral latest-wins view. `craft-live-relay` is the
//! shared server half behind that contract: the session table, the replicas, the lock table, the
//! logical clock and the append-only journal. [`LiveRelay`] binds that backend to the room this
//! crate already owns, so an app is written against the contract without knowing about versions,
//! change sets, the retry window or the in-process network: those stay the internal seam under it.
//!
//! What maps where:
//!
//! - a session is a room participant: the session id the shared relay mints is the actor, the
//!   replica is the relay's grant, and the role is narrowed to the two the cabinet has
//!   ([`adapter_role`]: `comment` may not change the drawing here, so it is a viewer);
//! - [`Body::Command`] is one request the room's executor runs. The shared relay checks the role
//!   and the scope lock and reserves the sequence; the journal it appends to runs the command on
//!   the room before the sequence is acknowledged, so a refused command moves nothing. The durable
//!   record at that sequence is the change-set [`Body::Frame`], not the command;
//! - the tail a joining peer receives is the room's journal, one [`Body::Frame`] per committed
//!   version carrying the change set as JSON, so a replica catches up the way it catches up
//!   through the network ([`changes_in_tail`] decodes it). The shared relay's own counter is
//!   internal: the contract's `Sequence` is the room's version;
//! - presence is the payload bytes the app chose, kept latest-wins per session and kind by the
//!   shared backend; it never enters a version, the journal or a snapshot.
//! - the counters a host scrapes are [`Counters`] (`/metrics`): a command is counted once as
//!   accepted or refused, a session once when it joins and once when it leaves, and a frame over
//!   [`MAX_FRAME_BYTES`] is refused and counted before the room sees it.
//!
//! The lock-free text surface is [`craft_live::Texts`] beside the session, not a [`Body`]: a text
//! moves no version and takes no lock, so it is not sequenced here. The trait carries no session,
//! so the transport checks a writer with [`LiveRelay::text_writer`] before it calls the surface,
//! exactly as it checks the role of a submitted command. [`Body::Crdt`] and client
//! frames ([`Body::Frame`]) are refused: the app has no generic CRDT body and no opaque relay
//! frames, and an answer that pretended otherwise would be a silent divergence. The relay's clock
//! is logical; the host advances it with [`LiveRelay::advance_ms`] on the same beat it publishes
//! presence on.
//!
//! The journal belongs to the host: [`LiveRelay::with_journal`] replays the store a deployment
//! kept and [`LiveRelay::journal`] hands it back, so the adapter never keeps a second copy of it.
//! What the store holds at each sequence is the change set the room committed there, so
//! [`LiveRelay::restore`] rebuilds the room from a checkpoint and the frames after it without
//! running a command a second time. A store that refuses an append refuses the command and leaves
//! the shared counter where it was: the executor already ran, so the host restarts the process
//! from the store instead of continuing on a drawing that is ahead of it.
//!
//! A store cannot append forever: [`LiveRelay::checkpoint`] is the drawing, its version and the
//! durable sequence a host serialises on its compaction beat, and [`compact`](crate::compact)
//! writes that snapshot beside the journal and drops the records it covers. A restart from the
//! pair reaches the same version, and [`LiveRelay::replay`] hands a peer that is behind the
//! compacted floor the snapshot and the tail after it. [`retain`](crate::retain) runs that beat
//! only when the configured byte ceiling or version time to live is exceeded.
//!
//! The wire, the socket, TLS, authentication and the cabinet endpoint stay on the host's side:
//! this type runs behind them, over the same room the in-process network uses.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

pub use cadcraft_collab_client::{FrameError, changes_in_tail, changes_of};
use cadcraft_collab_client::{Role, SnapshotChunk, split_snapshot};
use cadcraft_doc::geom::Bounds2;
use cadcraft_doc::{Drawing, Space};
use craft_live::{
    Body, DocumentId, Entry as LiveEntry, Frame, Join, JoinRequest, Joined, Lock, PeerPresence, Presence as LivePresence, PresenceError, RgaEngine,
    Scope, Sequence, Session as LiveSession, SessionError, SessionId, TextEngine, TextError, TextId, TextOp, TextState, Texts,
};
use craft_live_relay::{Envelope, Journal, MemoryJournal, Relay, RelayError};

use crate::journal::{Entry, ReplayError};
use crate::metrics::{Counters, MAX_FRAME_BYTES};
use crate::room::{Executor, Peer, RefusalReason, Room, Snapshot, VisiblePage};

/// The room window every contract session is admitted under: one relay link per session, so the
/// session id is the actor and the window is this constant.
const WINDOW: &str = "relay";

/// The drawing, its version and the durable sequence, as the host persists one snapshot.
///
/// The store keeps the serialised drawing (DXF in the application) beside a journal truncated to
/// `version`; [`Checkpoint::chunks`] splits it for a joining peer exactly as a live snapshot does.
#[derive(Clone, Debug, PartialEq)]
pub struct Checkpoint {
    /// The room version the drawing shows.
    pub version: u64,
    /// The journal's durable counter there; the room's version while the relay is healthy.
    pub sequence: u64,
    /// The authoritative drawing.
    pub drawing: Drawing,
}

impl Checkpoint {
    /// Split the snapshot into the 512 KiB chunks a joining peer receives.
    pub fn chunks(&self, write: impl FnOnce(&Drawing) -> Vec<u8>) -> Vec<SnapshotChunk> {
        split_snapshot(self.version, &write(&self.drawing))
    }
}

/// What a joining peer needs when the journal no longer reaches the version it shows.
///
/// The host sends the snapshot through its own channel (the same chunks a first join uses) and
/// then the tail frames; both are applied in order, never the commands again.
#[derive(Clone, Debug, PartialEq)]
pub struct Replay {
    /// The drawing at the compacted floor, when the requested version is behind it.
    pub snapshot: Option<Snapshot>,
    /// The frames committed after the snapshot (or after the peer's own version).
    pub tail: Vec<LiveEntry>,
    /// The room's version after the tail.
    pub sequence: Sequence,
}

/// The room and the sequences each session has already been handed.
struct RoomState {
    room: Room,
    /// The room version whose tail a session was last handed; a resume continues from here, so a
    /// change set is never replayed twice.
    acked: BTreeMap<SessionId, Sequence>,
}

impl RoomState {
    /// The committed versions after `after`, as the bodies a joining peer applies.
    fn tail(&self, after: Sequence) -> Result<Vec<LiveEntry>, SessionError> {
        if after.0 > self.room.version() {
            return Err(SessionError::SequenceAhead);
        }
        let entries = self.room.entries_since(after.0).map_err(|error| match error {
            ReplayError::Gap { expected, got } => SessionError::Invalid(format!(
                "this relay's journal starts after version {got} (at {expected}); take a snapshot from the host instead"
            )),
            ReplayError::Apply { version, reason } => SessionError::Invalid(format!("version {version} does not replay: {reason}")),
        })?;
        entries
            .into_iter()
            .map(|entry| {
                let bytes = serde_json::to_vec(&entry.changes)
                    .map_err(|error| SessionError::Invalid(format!("the change set of version {} does not encode: {error}", entry.version)))?;
                Ok(LiveEntry { sequence: Sequence(entry.version), body: Body::Frame(Frame::new(bytes)) })
            })
            .collect()
    }
}

/// The journal the shared relay appends every accepted operation to, over the host's store.
///
/// A command is run on the room here, under the same lock the shared relay holds while it reserves
/// the sequence, and what is written to the host's store is the change set it produced at that
/// sequence. A refused command returns an error, so the shared relay does not advance its counter;
/// the room's executor contract leaves the drawing as it found it. A store that refuses the write
/// does the same, but the command it was asked to keep has already run: the room is then ahead of
/// the durable point and the host restarts from the store.
struct RoomJournal {
    room: Arc<Mutex<RoomState>>,
    /// The session whose command is being journaled right now. Contract calls are serialized, so
    /// one slot is enough to carry the peer the room needs into the append.
    current: Arc<Mutex<Option<Peer>>>,
    /// The durable store the host owns. Nothing is kept here beside it.
    store: Arc<dyn Journal>,
    /// The version a snapshot covers; the store holds only the records after it. The shared relay
    /// numbers from one, so its envelopes are renumbered against this floor on replay and the
    /// absolute version is written back on append.
    base: u64,
}

impl Journal for RoomJournal {
    fn read_all(&self) -> Result<Vec<Vec<u8>>, String> {
        let raw = self.store.read_all()?;
        let mut out = Vec::with_capacity(raw.len());
        for bytes in raw {
            let envelope = Envelope::decode(&bytes).map_err(|error| error.to_string())?;
            let absolute = envelope.sequence.0;
            if absolute <= self.base {
                continue;
            }
            let relative = absolute - self.base;
            let renamed = Envelope::new(Sequence(relative), envelope.body).encode().map_err(|error| error.to_string())?;
            out.push(renamed);
        }
        Ok(out)
    }

    fn append(&self, bytes: &[u8]) -> Result<(), String> {
        let envelope = Envelope::decode(bytes).map_err(|error| error.to_string())?;
        let absolute = self.base.checked_add(envelope.sequence.0).ok_or_else(|| "the journal's sequence is exhausted".to_owned())?;
        let peer = lock(&self.current).clone().ok_or_else(|| "no session is submitting".to_owned())?;
        let body = match &envelope.body {
            Body::Command { payload, .. } => {
                let payload = std::str::from_utf8(payload).map_err(|error| error.to_string())?;
                let id = format!("live-{absolute}");
                let mut state = lock(&self.room);
                let answer = state.room.submit(&peer, &id, payload).map_err(|refusal| match refusal.reason {
                    RefusalReason::NotInSession => "the participant left the room".to_owned(),
                    RefusalReason::Forbidden => "the participant may view the drawing, not change it".to_owned(),
                    RefusalReason::Refused(reason) => reason,
                    RefusalReason::TooLarge { entities, limit } => {
                        format!("the operation changes {entities} entities, above the {limit} the room admits in one command")
                    }
                })?;
                if answer.version != absolute {
                    return Err(format!("the room committed version {} where the relay reserved {absolute}", answer.version));
                }
                Body::Frame(Frame::new(serde_json::to_vec(&answer.changes).map_err(|error| error.to_string())?))
            }
            Body::Frame(_) => envelope.body.clone(),
            Body::Crdt { .. } => return Err("the text surface is not a sequenced body".to_owned()),
        };
        let stored = Envelope::new(Sequence(absolute), body).encode().map_err(|error| error.to_string())?;
        self.store.append(&stored)
    }
}

/// Why a relay could not come back from its journal.
#[derive(Debug, PartialEq, Eq)]
pub enum RestoreError {
    /// The store is not a contiguous relay journal from sequence one.
    Store(RelayError),
    /// The room is not at the version the journal ends at, so the next command would commit where
    /// the journal already reserved: the restart needs the checkpoint that matches the store.
    Version {
        /// The last sequence the store holds.
        journal: u64,
        /// The version the room was handed.
        room: u64,
    },
    /// An entry of the store is not the change set the room committed at its sequence.
    Entry {
        /// The sequence of the entry that does not decode.
        sequence: u64,
        /// What the change-set layer reported.
        reason: String,
    },
    /// The checkpoint and the journal do not join: the entry after the checkpoint is not the next
    /// version, or it does not apply to the checkpointed drawing.
    Replay(ReplayError),
}

impl std::fmt::Display for RestoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RestoreError::Store(error) => write!(f, "the journal does not replay: {error}"),
            RestoreError::Version { journal, room } => {
                write!(f, "the journal ends at sequence {journal} but the room is at version {room}; restart from the matching checkpoint")
            }
            RestoreError::Entry { sequence, reason } => write!(f, "the journal entry at sequence {sequence} is not a change set: {reason}"),
            RestoreError::Replay(error) => write!(f, "the checkpoint and the journal do not join: {error}"),
        }
    }
}

impl std::error::Error for RestoreError {}

impl From<RelayError> for RestoreError {
    fn from(error: RelayError) -> Self {
        RestoreError::Store(error)
    }
}

/// The room journal the host's store implies: one committed version per sequence.
fn journaled_entries(journal: &dyn Journal) -> Result<Vec<Entry>, RestoreError> {
    let mut entries = Vec::new();
    for raw in journal.read_all().map_err(|error| RestoreError::Store(RelayError::Journal(error)))? {
        let envelope = Envelope::decode(&raw).map_err(RelayError::Wire)?;
        let changes = changes_of(&envelope.body).map_err(|error| RestoreError::Entry { sequence: envelope.sequence.0, reason: error.to_string() })?;
        entries.push(Entry { version: envelope.sequence.0, changes });
    }
    Ok(entries)
}

/// The lock-free text surface: one opaque engine state per text id, never part of a version.
struct TextSurface {
    engine: RgaEngine,
    texts: BTreeMap<TextId, TextState>,
}

/// The live-session contract over one room, backed by the shared relay.
///
/// One relay serves one document. Joining mints the session, the replica and the room participant;
/// a command runs through the room's executor and is answered with the room's version; a joining
/// peer receives the journal tail as [`Body::Frame`] bodies. The room, its versions and the change
/// sets stay inside; an app sees sessions, locks, sequences and presence.
pub struct LiveRelay {
    document: DocumentId,
    /// The shared server half: session ids, replicas, scope locks, the logical clock, presence and
    /// the accepted-operation journal.
    relay: Relay,
    room: Arc<Mutex<RoomState>>,
    current: Arc<Mutex<Option<Peer>>>,
    /// The store the host owns. The shared relay appends through [`RoomJournal`], which runs the
    /// command first; this is the same store handed back, never a second copy.
    store: Arc<dyn Journal>,
    /// The version a snapshot covers: the store holds only the records after it. Zero for a relay
    /// that read a full journal; a restart from a truncated one sets it to the checkpoint's
    /// version, and the shared relay's relative numbering is shifted by it.
    base: u64,
    /// The drawing at `base`, when the relay came back from a snapshot. A peer behind `base` is
    /// handed this instead of a tail that no longer reaches it.
    snapshot: Option<Snapshot>,
    texts: Mutex<TextSurface>,
    /// What a host scrapes; zeroed counters when nobody wired the relay into `/metrics`.
    counters: Arc<Counters>,
    /// Contract calls that touch the room and its tail are serialized, so a join never catches a
    /// half-executed command and a retry cannot mint a second session.
    ops: Mutex<()>,
}

impl LiveRelay {
    /// A relay for `document` over `room`, with its clock at zero, nobody admitted and a fresh
    /// in-memory store. A room restored at a version takes [`LiveRelay::with_journal`] instead: a
    /// fresh store ends at sequence zero.
    pub fn new(document: DocumentId, room: Room) -> Self {
        let state = Arc::new(Mutex::new(RoomState { room, acked: BTreeMap::new() }));
        let current = Arc::new(Mutex::new(None));
        let store: Arc<dyn Journal> = Arc::new(MemoryJournal::new());
        let appender = RoomJournal { room: Arc::clone(&state), current: Arc::clone(&current), store: Arc::clone(&store), base: 0 };
        let appender: Arc<dyn Journal> = Arc::new(appender);
        // This store was just made and holds nothing, so the replay reads zero envelopes and
        // cannot fail; an empty `Relay` is the same relay over an empty store.
        let relay = Relay::with_journal(document.clone(), appender).unwrap_or_else(|_| Relay::new(document.clone()));
        Self::assemble(document, relay, state, current, store, 0, None)
    }

    /// A relay that replays `journal` before it accepts anything new.
    ///
    /// The same journal passed to a second relay is a restart: the shared counter and the accepted
    /// change sets come back, and a joining peer is handed them as its tail. `room` has to be the
    /// authoritative drawing at the journal's head — [`LiveRelay::restore`] builds it from a
    /// checkpoint and the store — because the next command commits at the next version.
    pub fn with_journal(document: DocumentId, room: Room, journal: Arc<dyn Journal>) -> Result<Self, RestoreError> {
        Self::with_journal_at(document, room, journal, 0, None)
    }

    /// The same restart, with `base` versions already covered by a snapshot the host kept.
    fn with_journal_at(
        document: DocumentId,
        room: Room,
        journal: Arc<dyn Journal>,
        base: u64,
        snapshot: Option<Snapshot>,
    ) -> Result<Self, RestoreError> {
        let version = room.version();
        let state = Arc::new(Mutex::new(RoomState { room, acked: BTreeMap::new() }));
        let current = Arc::new(Mutex::new(None));
        let appender = RoomJournal { room: Arc::clone(&state), current: Arc::clone(&current), store: Arc::clone(&journal), base };
        let appender: Arc<dyn Journal> = Arc::new(appender);
        let relay = Relay::with_journal(document.clone(), appender)?;
        if base.saturating_add(relay.sequence().0) != version {
            return Err(RestoreError::Version { journal: base.saturating_add(relay.sequence().0), room: version });
        }
        Ok(Self::assemble(document, relay, state, current, journal, base, snapshot))
    }

    /// A relay restarted from a checkpoint and the store the host kept.
    ///
    /// `checkpoint` is the drawing the host saved at some version; the store's frames after it are
    /// the change sets the room committed since, and they are applied — never the commands again —
    /// so a command whose result depends on its order of arrival cannot land twice. The retry
    /// window starts empty, as it does for any restart: a client that resends an identifier the
    /// window no longer holds runs it again.
    pub fn restore(
        document: DocumentId,
        checkpoint: Snapshot,
        executor: impl Executor + 'static,
        journal: Arc<dyn Journal>,
    ) -> Result<Self, RestoreError> {
        let entries = journaled_entries(journal.as_ref())?;
        let base = checkpoint.version;
        let snapshot = checkpoint.clone();
        let room = Room::restore(checkpoint, &entries, executor).map_err(RestoreError::Replay)?;
        Self::with_journal_at(document, room, journal, base, Some(snapshot))
    }

    fn assemble(
        document: DocumentId,
        relay: Relay,
        room: Arc<Mutex<RoomState>>,
        current: Arc<Mutex<Option<Peer>>>,
        store: Arc<dyn Journal>,
        base: u64,
        snapshot: Option<Snapshot>,
    ) -> Self {
        LiveRelay {
            document,
            relay,
            room,
            current,
            store,
            base,
            snapshot,
            texts: Mutex::new(TextSurface { engine: RgaEngine, texts: BTreeMap::new() }),
            counters: Counters::shared(),
            ops: Mutex::new(()),
        }
    }

    /// Count into `counters`, the ones the host's `/metrics` publishes.
    pub fn metered(self, counters: Arc<Counters>) -> Self {
        LiveRelay { counters, ..self }
    }

    /// The store the host owns, for a restart or an external store.
    pub fn journal(&self) -> Arc<dyn Journal> {
        Arc::clone(&self.store)
    }

    /// The durable counter: the sequence of the last accepted command in the store. It is the
    /// room's version while the relay is healthy; a store that refused an append leaves it behind.
    pub fn sequence(&self) -> u64 {
        self.base.saturating_add(self.relay.sequence().0)
    }

    /// The drawing, its version and the durable sequence, as a host persists one snapshot.
    ///
    /// A host calls this on its compaction beat, serialises the drawing in its own format and
    /// hands the bytes to its store beside the journal; nothing here reads a file format.
    pub fn checkpoint(&self) -> Checkpoint {
        // The sequence and the room move together under the ops lock: a command that commits
        // while the host serialises the drawing is after the snapshot and stays in the tail.
        let _ops = lock(&self.ops);
        let sequence = self.sequence();
        let state = lock(&self.room);
        Checkpoint { version: state.room.version(), sequence, drawing: state.room.drawing().clone() }
    }

    /// What a joining peer needs when the journal no longer reaches the version it shows.
    ///
    /// `Ok` with `snapshot: None` is the ordinary case: the tail alone catches the peer up. A
    /// snapshot is returned when the peer is behind the compacted floor; the host sends it and the
    /// tail beside it, and the peer applies the snapshot and then the frames.
    pub fn replay(&self, after: Sequence) -> Result<Replay, SessionError> {
        let _ops = lock(&self.ops);
        self.replay_locked(after)
    }

    fn replay_locked(&self, after: Sequence) -> Result<Replay, SessionError> {
        let state = lock(&self.room);
        if after.0 > state.room.version() {
            return Err(SessionError::SequenceAhead);
        }
        if let Ok(tail) = state.tail(after) {
            return Ok(Replay { snapshot: None, tail, sequence: Sequence(state.room.version()) });
        }
        // The room's journal starts after `after`. A snapshot is the only honest answer; the tail
        // after it is whatever the journal still holds.
        let snapshot = match &self.snapshot {
            Some(checkpoint) if after.0 < checkpoint.version => checkpoint.clone(),
            _ => state.room.snapshot(),
        };
        let tail = state.tail(Sequence(snapshot.version)).unwrap_or_default();
        Ok(Replay { snapshot: Some(snapshot), tail, sequence: Sequence(state.room.version()) })
    }

    /// The version the authoritative drawing shows.
    pub fn version(&self) -> u64 {
        lock(&self.room).room.version()
    }

    /// What the authoritative drawing holds that CADCraft does not model (TASK.md §6): the host
    /// shows it after a join and after a commit, and writes it to the cabinet's audit beside
    /// `not_saved`. A join hands the drawing to the newcomer, so the list travels with it.
    pub fn unsupported(&self) -> cadcraft_doc::Unsupported {
        lock(&self.room).room.unsupported()
    }

    /// One page of a space's visible area at the current version (TASK.md §7 big drawings).
    ///
    /// The host asks this with the viewport a peer looks at and sends the page on its own channel,
    /// as it sends snapshot chunks: the shared contract carries no viewport request, so the wire
    /// stays the host's. Each page carries the version it was indexed at; a peer that sees a new
    /// version starts its cursor at zero.
    pub fn visible_area(&self, space: &Space, area: &Bounds2, after: usize, cap: usize) -> VisiblePage {
        let _ops = lock(&self.ops);
        let mut state = lock(&self.room);
        state.room.visible_area(space, area, after, cap)
    }

    /// Move the relay's logical clock forward; the host does this on its presence beat, so a lock
    /// or an answer that stopped being refreshed goes on schedule.
    pub fn advance_ms(&self, ms: u64) {
        self.relay.advance_ms(ms);
    }

    /// Whether `session` may create or change a text. The contract's [`Texts`] carries no session,
    /// so the transport asks this before it calls the surface: an editor writes, a comment or a
    /// viewer is refused, and an unknown session is absent.
    pub fn text_writer(&self, document: &DocumentId, session: &SessionId) -> Result<(), TextError> {
        if document != &self.document {
            return Err(TextError::Unknown);
        }
        match lock(&self.room).room.role(session.as_str(), WINDOW) {
            None => Err(TextError::Absent),
            Some(Role::Editor) => Ok(()),
            Some(Role::Viewer) => Err(TextError::Invalid),
        }
    }

    fn same_document(&self, document: &DocumentId) -> Result<(), SessionError> {
        if document == &self.document {
            Ok(())
        } else {
            Err(SessionError::Invalid(format!("this relay serves `{}`, not `{document}`", self.document)))
        }
    }

    /// A join whose peer may be behind the compacted floor: the snapshot it needs and the join.
    ///
    /// The transport calls this instead of [`Session::join`] when it can send a snapshot first.
    /// The snapshot is `None` for an ordinary join; the tail in both values is the same and must
    /// be applied once.
    pub fn join_with_snapshot(&self, document: &DocumentId, request: &JoinRequest) -> Result<(Option<Snapshot>, Joined), SessionError> {
        let _ops = lock(&self.ops);
        self.same_document(document)?;
        let after = match &request.resume {
            Join::Session(session) => lock(&self.room).acked.get(session).copied().unwrap_or(Sequence(0)),
            Join::After(after) => *after,
            Join::New => Sequence(0),
        };
        let replay = self.replay_locked(after)?;
        let joined = self.join_locked(document, request, Some(replay.tail.clone()))?;
        Ok((replay.snapshot, joined))
    }

    fn join_locked(&self, document: &DocumentId, request: &JoinRequest, tail: Option<Vec<LiveEntry>>) -> Result<Joined, SessionError> {
        // A resume keeps its session, its replica and its locks; what it missed is the tail after
        // the last version it was handed. The shared relay refuses a session it never minted.
        if let Join::Session(session) = &request.resume {
            let joined = self.relay.join(document, request)?;
            let mut state = lock(&self.room);
            let after = state.acked.get(session).copied().unwrap_or(Sequence(0));
            let tail = match tail {
                Some(tail) => tail,
                None => state.tail(after)?,
            };
            let sequence = Sequence(state.room.version());
            if !state.room.is_member(session.as_str(), WINDOW) {
                state.room.join(Peer::new(session.as_str(), WINDOW, adapter_role(joined.peer.role)));
                self.counters.session_joined();
            }
            state.acked.insert(session.clone(), sequence);
            return Ok(Joined {
                session: session.clone(),
                peer: joined.peer,
                relay: joined.relay,
                sequence,
                replica: joined.replica,
                resumed: true,
                tail,
                locks: joined.locks,
            });
        }

        // `Join::New` and `Join::After` both mint a session; the tail is validated against the
        // room before that, so a gap or a sequence ahead leaves no session behind.
        let after = match &request.resume {
            Join::After(after) => *after,
            _ => Sequence(0),
        };
        let tail = match tail {
            Some(tail) => tail,
            None => lock(&self.room).tail(after)?,
        };
        // The shared counter is internal here; a fresh session is always its `Join::New`.
        let fresh = JoinRequest { display: request.display.clone(), role: request.role, resume: Join::New };
        let joined = self.relay.join(document, &fresh)?;
        let mut state = lock(&self.room);
        state.room.join(Peer::new(joined.session.as_str(), WINDOW, adapter_role(joined.peer.role)));
        self.counters.session_joined();
        let sequence = Sequence(state.room.version());
        state.acked.insert(joined.session.clone(), sequence);
        Ok(Joined {
            session: joined.session,
            peer: joined.peer,
            relay: joined.relay,
            sequence,
            replica: joined.replica,
            resumed: false,
            tail,
            locks: joined.locks,
        })
    }
}

impl LiveSession for LiveRelay {
    fn join(&self, document: &DocumentId, request: &JoinRequest) -> Result<Joined, SessionError> {
        let _ops = lock(&self.ops);
        self.same_document(document)?;
        self.join_locked(document, request, None)
    }

    fn acquire(&self, document: &DocumentId, session: &SessionId, scope: &Scope, ttl_ms: u64) -> Result<Lock, SessionError> {
        self.same_document(document)?;
        self.relay.acquire(document, session, scope, ttl_ms)
    }

    fn refresh(&self, document: &DocumentId, session: &SessionId, scope: &Scope, ttl_ms: u64) -> Result<Lock, SessionError> {
        self.same_document(document)?;
        self.relay.refresh(document, session, scope, ttl_ms)
    }

    fn release(&self, document: &DocumentId, session: &SessionId, scope: &Scope) -> Result<(), SessionError> {
        self.same_document(document)?;
        self.relay.release(document, session, scope)
    }

    fn submit(&self, document: &DocumentId, session: &SessionId, body: Body) -> Result<Sequence, SessionError> {
        let result = self.submit_counted(document, session, body);
        match &result {
            Ok(_) => self.counters.command_accepted(),
            Err(_) => self.counters.command_refused(),
        }
        result
    }

    fn leave(&self, document: &DocumentId, session: &SessionId) -> Result<(), SessionError> {
        let _ops = lock(&self.ops);
        self.same_document(document)?;
        LiveSession::leave(&self.relay, document, session)?;
        let mut state = lock(&self.room);
        if state.room.leave(session.as_str(), WINDOW) {
            self.counters.session_left();
        }
        state.acked.remove(session);
        Ok(())
    }
}

impl LiveRelay {
    fn submit_counted(&self, document: &DocumentId, session: &SessionId, body: Body) -> Result<Sequence, SessionError> {
        let _ops = lock(&self.ops);
        self.same_document(document)?;
        match &body {
            Body::Command { payload, .. } if payload.len() > MAX_FRAME_BYTES => {
                self.counters.frame_refused();
                return Err(SessionError::Invalid(format!("the command frame is {} bytes, above the {MAX_FRAME_BYTES} byte limit", payload.len())));
            }
            Body::Command { .. } => {}
            Body::Crdt { .. } => {
                return Err(SessionError::Invalid(
                    "the text surface is its own contract (`Texts`); a crdt body carries no text operation here".into(),
                ));
            }
            Body::Frame(_) => {
                return Err(SessionError::Invalid("this relay returns change sets in frames; it does not accept them from a client".into()));
            }
        }
        // The cabinet narrows a comment to a viewer; the shared relay refuses only `View`.
        let role = lock(&self.room).room.role(session.as_str(), WINDOW).ok_or(SessionError::UnknownSession)?;
        if role == Role::Viewer {
            return Err(SessionError::ReadOnly);
        }
        // The shared relay checks role and scope lock, then journals; the append below runs the
        // command on the room. The peer is what the room's executor knows the session by.
        *lock(&self.current) = Some(Peer::new(session.as_str(), WINDOW, role));
        let answer = self.relay.submit(document, session, body);
        *lock(&self.current) = None;
        answer?;
        // The contract's sequence is the room's version; the shared counter is the journal's own.
        Ok(Sequence(lock(&self.room).room.version()))
    }
}

impl LivePresence for LiveRelay {
    fn publish(&self, document: &DocumentId, session: &SessionId, kind: &str, payload: Vec<u8>) -> Result<(), PresenceError> {
        LivePresence::publish(&self.relay, document, session, kind, payload)
    }

    fn snapshot(&self, document: &DocumentId) -> Result<Vec<PeerPresence>, PresenceError> {
        LivePresence::snapshot(&self.relay, document)
    }

    fn leave(&self, document: &DocumentId, session: &SessionId) -> Result<(), PresenceError> {
        LivePresence::leave(&self.relay, document, session)
    }
}

/// The lock-free text surface. A text is created before it is used, and an operation merges with
/// the engine's own rule, so the relay stores no order and moves no version. The contract carries
/// no session: the transport checks the role and admits the connection, exactly as it does for a
/// command.
impl Texts for LiveRelay {
    fn create(&self, document: &DocumentId, text: &TextId) -> Result<TextState, TextError> {
        if document != &self.document {
            return Err(TextError::Unknown);
        }
        let mut state = lock(&self.texts);
        let empty = state.engine.empty();
        Ok(state.texts.entry(text.clone()).or_insert(empty).clone())
    }

    fn apply(&self, document: &DocumentId, text: &TextId, op: &TextOp) -> Result<TextState, TextError> {
        if document != &self.document {
            return Err(TextError::Unknown);
        }
        let mut state = lock(&self.texts);
        let current = state.texts.get(text).cloned().ok_or(TextError::Unknown)?;
        let next = state.engine.apply(&current, op);
        state.texts.insert(text.clone(), next.clone());
        Ok(next)
    }

    fn state(&self, document: &DocumentId, text: &TextId) -> Result<TextState, TextError> {
        if document != &self.document {
            return Err(TextError::Unknown);
        }
        lock(&self.texts).texts.get(text).cloned().ok_or(TextError::Unknown)
    }

    fn text(&self, document: &DocumentId, text: &TextId) -> Result<String, TextError> {
        if document != &self.document {
            return Err(TextError::Unknown);
        }
        let state = lock(&self.texts);
        let held = state.texts.get(text).ok_or(TextError::Unknown)?;
        Ok(state.engine.text(held))
    }
}

/// A panic in one request must not take the room down with the lock: the state is consistent when
/// the guard drops, so the poisoned one is reused.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The contract's role for the cabinet's: an editor edits, a viewer views.
pub fn contract_role(role: Role) -> craft_live::Role {
    match role {
        Role::Editor => craft_live::Role::Edit,
        Role::Viewer => craft_live::Role::View,
    }
}

/// The cabinet's role for the contract's. `comment` may annotate but not change the drawing, and
/// the cabinet has no third value for it, so it narrows to a viewer.
pub fn adapter_role(role: craft_live::Role) -> Role {
    match role {
        craft_live::Role::Edit => Role::Editor,
        craft_live::Role::Comment | craft_live::Role::View => Role::Viewer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_contract_role_narrows_to_the_two_the_cabinet_has() {
        assert_eq!(adapter_role(craft_live::Role::Edit), Role::Editor);
        assert_eq!(adapter_role(craft_live::Role::Comment), Role::Viewer, "a comment is not a drawing permission here");
        assert_eq!(adapter_role(craft_live::Role::View), Role::Viewer);
        assert_eq!(contract_role(Role::Editor), craft_live::Role::Edit);
        assert_eq!(contract_role(Role::Viewer), craft_live::Role::View);
    }
}
