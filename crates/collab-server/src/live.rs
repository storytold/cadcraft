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
//! The wire, the socket, TLS, authentication and the cabinet endpoint stay on the host's side:
//! this type runs behind them, over the same room the in-process network uses.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use cadcraft_collab_client::Role;
pub use cadcraft_collab_client::{FrameError, changes_in_tail, changes_of};
use craft_live::{
    Body, DocumentId, Entry as LiveEntry, Frame, Join, JoinRequest, Joined, Lock, PeerPresence, Presence as LivePresence, PresenceError, RgaEngine,
    Scope, Sequence, Session as LiveSession, SessionError, SessionId, TextEngine, TextError, TextId, TextOp, TextState, Texts,
};
use craft_live_relay::{Envelope, Journal, Relay};

use crate::journal::ReplayError;
use crate::room::{Peer, RefusalReason, Room};

/// The room window every contract session is admitted under: one relay link per session, so the
/// session id is the actor and the window is this constant.
const WINDOW: &str = "relay";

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

/// The journal the shared relay appends every accepted operation to.
///
/// A command is run on the room here, under the same lock the shared relay holds while it reserves
/// the sequence, and what is kept for a restart is the change set it produced at that sequence. A
/// refused command returns an error, so the shared relay does not advance its counter; the room's
/// executor contract leaves the drawing as it found it.
struct RoomJournal {
    room: Arc<Mutex<RoomState>>,
    /// The session whose command is being journaled right now. Contract calls are serialized, so
    /// one slot is enough to carry the peer the room needs into the append.
    current: Arc<Mutex<Option<Peer>>>,
    entries: Mutex<Vec<Vec<u8>>>,
}

impl Journal for RoomJournal {
    fn read_all(&self) -> Result<Vec<Vec<u8>>, String> {
        Ok(lock(&self.entries).clone())
    }

    fn append(&self, bytes: &[u8]) -> Result<(), String> {
        let envelope = Envelope::decode(bytes).map_err(|error| error.to_string())?;
        let peer = lock(&self.current).clone().ok_or_else(|| "no session is submitting".to_owned())?;
        let body = match &envelope.body {
            Body::Command { payload, .. } => {
                let payload = std::str::from_utf8(payload).map_err(|error| error.to_string())?;
                let id = format!("live-{}", envelope.sequence.0);
                let mut state = lock(&self.room);
                let answer = state.room.submit(&peer, &id, payload).map_err(|refusal| match refusal.reason {
                    RefusalReason::NotInSession => "the participant left the room".to_owned(),
                    RefusalReason::Forbidden => "the participant may view the drawing, not change it".to_owned(),
                    RefusalReason::Refused(reason) => reason,
                })?;
                if answer.version != envelope.sequence.0 {
                    return Err(format!("the room committed version {} where the relay reserved {}", answer.version, envelope.sequence.0));
                }
                Body::Frame(Frame::new(serde_json::to_vec(&answer.changes).map_err(|error| error.to_string())?))
            }
            Body::Frame(_) => envelope.body.clone(),
            Body::Crdt { .. } => return Err("the text surface is not a sequenced body".to_owned()),
        };
        let stored = Envelope::new(envelope.sequence, body).encode().map_err(|error| error.to_string())?;
        lock(&self.entries).push(stored);
        Ok(())
    }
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
    texts: Mutex<TextSurface>,
    /// Contract calls that touch the room and its tail are serialized, so a join never catches a
    /// half-executed command and a retry cannot mint a second session.
    ops: Mutex<()>,
}

impl LiveRelay {
    /// A relay for `document` over `room`, with its clock at zero and nobody admitted.
    pub fn new(document: DocumentId, room: Room) -> Self {
        let state = Arc::new(Mutex::new(RoomState { room, acked: BTreeMap::new() }));
        let current = Arc::new(Mutex::new(None));
        let journal = Arc::new(RoomJournal { room: Arc::clone(&state), current: Arc::clone(&current), entries: Mutex::new(Vec::new()) });
        // A freshly built journal is empty, so replaying it cannot fail; the fallback only keeps
        // the constructor infallible without a panic.
        let relay = Relay::with_journal(document.clone(), journal).unwrap_or_else(|_| Relay::new(document.clone()));
        LiveRelay {
            document,
            relay,
            room: state,
            current,
            texts: Mutex::new(TextSurface { engine: RgaEngine, texts: BTreeMap::new() }),
            ops: Mutex::new(()),
        }
    }

    /// The version the authoritative drawing shows.
    pub fn version(&self) -> u64 {
        lock(&self.room).room.version()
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
}

impl LiveSession for LiveRelay {
    fn join(&self, document: &DocumentId, request: &JoinRequest) -> Result<Joined, SessionError> {
        let _ops = lock(&self.ops);
        self.same_document(document)?;

        // A resume keeps its session, its replica and its locks; what it missed is the tail after
        // the last version it was handed. The shared relay refuses a session it never minted.
        if let Join::Session(session) = &request.resume {
            let joined = self.relay.join(document, request)?;
            let mut state = lock(&self.room);
            let after = state.acked.get(session).copied().unwrap_or(Sequence(0));
            let tail = state.tail(after)?;
            let sequence = Sequence(state.room.version());
            if !state.room.is_member(session.as_str(), WINDOW) {
                state.room.join(Peer::new(session.as_str(), WINDOW, adapter_role(joined.peer.role)));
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
        let tail = lock(&self.room).tail(after)?;
        // The shared counter is internal here; a fresh session is always its `Join::New`.
        let fresh = JoinRequest { display: request.display.clone(), role: request.role, resume: Join::New };
        let joined = self.relay.join(document, &fresh)?;
        let mut state = lock(&self.room);
        state.room.join(Peer::new(joined.session.as_str(), WINDOW, adapter_role(joined.peer.role)));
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
        let _ops = lock(&self.ops);
        self.same_document(document)?;
        match &body {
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

    fn leave(&self, document: &DocumentId, session: &SessionId) -> Result<(), SessionError> {
        let _ops = lock(&self.ops);
        self.same_document(document)?;
        LiveSession::leave(&self.relay, document, session)?;
        let mut state = lock(&self.room);
        state.room.leave(session.as_str(), WINDOW);
        state.acked.remove(session);
        Ok(())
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
