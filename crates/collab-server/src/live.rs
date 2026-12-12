//! The RFC-0020 live-session contract over one room, and nothing else.
//!
//! `craft-live` (craft-libs#8139) is the vendor-neutral half of a shared session: [`Session`]
//! mints the session, orders structured submissions under opaque scope locks and answers with a
//! persistent sequence; [`Presence`] is an ephemeral latest-wins view. [`LiveRelay`] is that
//! contract implemented on top of the room this crate already owns, so an app can be written
//! against the contract without knowing about versions, change sets, the retry window or the
//! in-process network: those stay the internal seam under it.
//!
//! What maps where:
//!
//! - a session is a room participant: the session id the relay mints is the actor and the role
//!   is narrowed to the two the cabinet has ([`adapter_role`]: `comment` may not change the
//!   drawing here, so it is a viewer);
//! - [`Body::Command`] is one request the room's executor runs; its answer is the room's version,
//!   handed back as a [`Sequence`]. A command needs its scope lock, exactly as the contract says;
//!   the lock table lives here, because a room has no locks;
//! - the tail a joining peer receives is the room's journal, one [`Body::Frame`] per committed
//!   version carrying the change set as JSON, so a replica catches up the way it catches up
//!   through the network ([`changes_in_tail`] decodes it);
//! - presence is the payload bytes the app chose, kept latest-wins per session and kind; it never
//!   enters a version, the journal or a snapshot.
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
use std::sync::{Mutex, MutexGuard};

use cadcraft_collab_client::Role;
pub use cadcraft_collab_client::{FrameError, changes_in_tail, changes_of};
use craft_live::{
    Body, DocumentId, Entry as LiveEntry, Frame, Join, JoinRequest, Joined, Lock, Peer as LivePeer, PeerId, PeerPresence, Presence as LivePresence,
    PresenceError, RelayId, ReplicaId, RgaEngine, Scope, Sequence, Session as LiveSession, SessionError, SessionId, TextEngine, TextError, TextId,
    TextOp, TextState, Texts,
};

use crate::journal::ReplayError;
use crate::room::{Peer, RefusalReason, Room};

/// The room window every contract session is admitted under: one relay link per session, so the
/// session id is the actor and the window is this constant.
const WINDOW: &str = "relay";

/// One admitted session: who it is in the contract's words, the replica the relay granted and the
/// sequence its replica has already reached.
#[derive(Clone)]
struct Admitted {
    peer: LivePeer,
    replica: ReplicaId,
    ack: Sequence,
}

/// One held scope lock and when it stops being held.
struct Held {
    session: SessionId,
    expires_at_ms: u64,
}

struct State {
    document: DocumentId,
    relay: RelayId,
    room: Room,
    now_ms: u64,
    next_session: u64,
    next_replica: u64,
    next_request: u64,
    sessions: BTreeMap<SessionId, Admitted>,
    locks: BTreeMap<Scope, Held>,
    presence: BTreeMap<(SessionId, String), Vec<u8>>,
    /// The lock-free text surface: one opaque engine state per text id, never part of a version.
    engine: RgaEngine,
    texts: BTreeMap<TextId, TextState>,
}

impl State {
    /// Drop the locks whose time to live has passed; a lock is held while `expires_at > now`.
    fn purge_locks(&mut self) {
        let now = self.now_ms;
        self.locks.retain(|_, held| held.expires_at_ms > now);
    }

    fn same_document(&self, document: &DocumentId) -> Result<(), SessionError> {
        if document == &self.document {
            Ok(())
        } else {
            Err(SessionError::Invalid(format!("this relay serves `{}`, not `{document}`", self.document)))
        }
    }

    /// The admitted session, or `UnknownSession`: the relay mints session ids, so one it never
    /// minted (or one that left) cannot act.
    fn admitted(&self, session: &SessionId) -> Result<&Admitted, SessionError> {
        self.sessions.get(session).ok_or(SessionError::UnknownSession)
    }

    /// The committed versions after `after`, as the bodies a joining peer applies.
    fn tail(&self, after: u64) -> Result<Vec<LiveEntry>, SessionError> {
        if after > self.room.version() {
            return Err(SessionError::SequenceAhead);
        }
        let entries = self.room.entries_since(after).map_err(|error| match error {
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

    /// The locks this session still holds, with the time left on each, oldest scope first.
    fn held_locks(&self, session: &SessionId) -> Vec<Lock> {
        self.locks
            .iter()
            .filter(|(_, held)| held.session == *session)
            .map(|(scope, held)| Lock {
                scope: scope.clone(),
                session: session.clone(),
                expires_in_ms: held.expires_at_ms.saturating_sub(self.now_ms),
            })
            .collect()
    }
}

/// The live-session contract over one room.
///
/// One relay serves one document. Joining mints the session, the replica and the room participant;
/// a command runs through the room's executor and is answered with the room's version; a joining
/// peer receives the journal tail as [`Body::Frame`] bodies. The room, its versions and the change
/// sets stay inside; an app sees sessions, locks, sequences and presence.
pub struct LiveRelay {
    state: Mutex<State>,
}

impl LiveRelay {
    /// A relay for `document` over `room`, with its clock at zero and nobody admitted.
    pub fn new(document: DocumentId, room: Room) -> Self {
        let relay = RelayId::new(format!("relay:{document}"));
        LiveRelay {
            state: Mutex::new(State {
                document,
                relay,
                room,
                now_ms: 0,
                next_session: 0,
                next_replica: 0,
                next_request: 0,
                sessions: BTreeMap::new(),
                locks: BTreeMap::new(),
                presence: BTreeMap::new(),
                engine: RgaEngine,
                texts: BTreeMap::new(),
            }),
        }
    }

    /// The version the authoritative drawing shows.
    pub fn version(&self) -> u64 {
        self.lock().room.version()
    }

    /// Move the relay's logical clock forward; the host does this on its presence beat, so a lock
    /// or an answer that stopped being refreshed goes on schedule.
    pub fn advance_ms(&self, ms: u64) {
        let mut state = self.lock();
        state.now_ms = state.now_ms.saturating_add(ms);
    }

    /// Whether `session` may create or change a text. The contract's [`Texts`] carries no session,
    /// so the transport asks this before it calls the surface: an editor writes, a comment or a
    /// viewer is refused, and an unknown session is absent.
    pub fn text_writer(&self, document: &DocumentId, session: &SessionId) -> Result<(), TextError> {
        let state = self.lock();
        if document != &state.document {
            return Err(TextError::Unknown);
        }
        let admitted = state.sessions.get(session).ok_or(TextError::Absent)?;
        if adapter_role(admitted.peer.role) == Role::Editor { Ok(()) } else { Err(TextError::Invalid) }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic in one request must not take the room down with the lock: the state is
        // consistent when the guard drops, so the poisoned one is reused.
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl LiveSession for LiveRelay {
    fn join(&self, document: &DocumentId, request: &JoinRequest) -> Result<Joined, SessionError> {
        let mut state = self.lock();
        state.same_document(document)?;
        state.purge_locks();

        // A reconnect keeps its session, its replica and its locks; what it missed is the tail
        // after the last version it acknowledged. The tail handed out is the peer's state now, so
        // the next resume starts from the head and does not replay change sets it already has.
        if let Join::Session(session) = &request.resume {
            let admitted = state.admitted(session)?.clone();
            let tail = state.tail(admitted.ack.0)?;
            let locks = state.held_locks(session);
            let sequence = Sequence(state.room.version());
            if let Some(record) = state.sessions.get_mut(session) {
                record.ack = sequence;
            }
            return Ok(Joined {
                session: session.clone(),
                peer: admitted.peer,
                relay: state.relay.clone(),
                sequence,
                replica: admitted.replica,
                resumed: true,
                tail,
                locks,
            });
        }

        let tail = match request.resume {
            Join::New => state.tail(0)?,
            Join::After(after) => state.tail(after.0)?,
            Join::Session(_) => Vec::new(),
        };

        let number = state.next_session;
        state.next_session = state.next_session.saturating_add(1);
        let replica = ReplicaId(state.next_replica);
        state.next_replica = state.next_replica.saturating_add(1);
        let session = SessionId::new(format!("session-{number}"));
        let peer = LivePeer { id: PeerId::new(session.as_str()), display: request.display.clone(), role: request.role, at: None };
        let _ = state.room.join(Peer::new(session.as_str(), WINDOW, adapter_role(request.role)));
        let sequence = Sequence(state.room.version());
        state.sessions.insert(session.clone(), Admitted { peer: peer.clone(), replica, ack: sequence });
        Ok(Joined { session, peer, relay: state.relay.clone(), sequence, replica, resumed: false, tail, locks: Vec::new() })
    }

    fn acquire(&self, document: &DocumentId, session: &SessionId, scope: &Scope, ttl_ms: u64) -> Result<Lock, SessionError> {
        let mut state = self.lock();
        state.same_document(document)?;
        state.admitted(session)?;
        state.purge_locks();
        if let Some(held) = state.locks.get(scope)
            && held.session != *session
        {
            return Err(SessionError::Locked { scope: scope.clone(), holder: PeerId::new(held.session.as_str()) });
        }
        let expires_at_ms = state.now_ms.saturating_add(ttl_ms);
        state.locks.insert(scope.clone(), Held { session: session.clone(), expires_at_ms });
        Ok(Lock { scope: scope.clone(), session: session.clone(), expires_in_ms: ttl_ms })
    }

    fn refresh(&self, document: &DocumentId, session: &SessionId, scope: &Scope, ttl_ms: u64) -> Result<Lock, SessionError> {
        let mut state = self.lock();
        state.same_document(document)?;
        state.admitted(session)?;
        state.purge_locks();
        match state.locks.get(scope) {
            Some(held) if held.session == *session => {}
            Some(held) => return Err(SessionError::Locked { scope: scope.clone(), holder: PeerId::new(held.session.as_str()) }),
            None => return Err(SessionError::LockRequired(scope.clone())),
        }
        let expires_at_ms = state.now_ms.saturating_add(ttl_ms);
        state.locks.insert(scope.clone(), Held { session: session.clone(), expires_at_ms });
        Ok(Lock { scope: scope.clone(), session: session.clone(), expires_in_ms: ttl_ms })
    }

    fn release(&self, document: &DocumentId, session: &SessionId, scope: &Scope) -> Result<(), SessionError> {
        let mut state = self.lock();
        state.same_document(document)?;
        state.admitted(session)?;
        state.purge_locks();
        if let Some(held) = state.locks.get(scope)
            && held.session != *session
        {
            return Err(SessionError::Locked { scope: scope.clone(), holder: PeerId::new(held.session.as_str()) });
        }
        state.locks.remove(scope);
        Ok(())
    }

    fn submit(&self, document: &DocumentId, session: &SessionId, body: Body) -> Result<Sequence, SessionError> {
        let mut state = self.lock();
        state.same_document(document)?;
        let admitted = state.admitted(session)?.clone();
        if adapter_role(admitted.peer.role) == Role::Viewer {
            return Err(SessionError::ReadOnly);
        }
        let (scope, payload) = match &body {
            Body::Command { scope, payload } => (scope, payload),
            Body::Crdt { .. } => {
                return Err(SessionError::Invalid(
                    "the text surface is its own contract (`Texts`); a crdt body carries no text operation here".into(),
                ));
            }
            Body::Frame(_) => {
                return Err(SessionError::Invalid("this relay returns change sets in frames; it does not accept them from a client".into()));
            }
        };
        state.purge_locks();
        match state.locks.get(scope) {
            Some(held) if held.session == *session => {}
            Some(held) => return Err(SessionError::Locked { scope: scope.clone(), holder: PeerId::new(held.session.as_str()) }),
            None => return Err(SessionError::LockRequired(scope.clone())),
        }
        let payload = std::str::from_utf8(payload).map_err(|error| SessionError::Invalid(format!("a command payload is UTF-8: {error}")))?;
        let number = state.next_request;
        state.next_request = state.next_request.saturating_add(1);
        let room_peer = Peer::new(session.as_str(), WINDOW, adapter_role(admitted.peer.role));
        let answer = state.room.submit(&room_peer, &format!("live-{number}"), payload).map_err(|refusal| match refusal.reason {
            RefusalReason::NotInSession => SessionError::UnknownSession,
            RefusalReason::Forbidden => SessionError::ReadOnly,
            RefusalReason::Refused(reason) => SessionError::Invalid(reason),
        })?;
        // The sequence is acknowledged when the tail carrying its change set is handed out, not
        // here: a contract client submits a command and has not applied the change set yet, so
        // moving `ack` now would hide it from the next resume and leave the replica behind.
        Ok(Sequence(answer.version))
    }

    fn leave(&self, document: &DocumentId, session: &SessionId) -> Result<(), SessionError> {
        let mut state = self.lock();
        state.same_document(document)?;
        state.admitted(session)?;
        state.room.leave(session.as_str(), WINDOW);
        state.sessions.remove(session);
        state.locks.retain(|_, held| held.session != *session);
        state.presence.retain(|(owner, _), _| owner != session);
        Ok(())
    }
}

impl LivePresence for LiveRelay {
    fn publish(&self, document: &DocumentId, session: &SessionId, kind: &str, payload: Vec<u8>) -> Result<(), PresenceError> {
        let mut state = self.lock();
        if document != &state.document {
            return Err(PresenceError::Absent);
        }
        if !state.sessions.contains_key(session) {
            return Err(PresenceError::UnknownSession);
        }
        state.presence.insert((session.clone(), kind.to_owned()), payload);
        Ok(())
    }

    fn snapshot(&self, document: &DocumentId) -> Result<Vec<PeerPresence>, PresenceError> {
        let state = self.lock();
        if document != &state.document {
            return Err(PresenceError::Absent);
        }
        let mut out = Vec::new();
        for ((session, kind), payload) in &state.presence {
            let Some(admitted) = state.sessions.get(session) else {
                continue;
            };
            out.push(PeerPresence { peer: admitted.peer.clone(), kind: kind.clone(), payload: payload.clone() });
        }
        Ok(out)
    }

    fn leave(&self, document: &DocumentId, session: &SessionId) -> Result<(), PresenceError> {
        let mut state = self.lock();
        if document != &state.document {
            return Err(PresenceError::Absent);
        }
        state.presence.retain(|(owner, _), _| owner != session);
        Ok(())
    }
}

/// The lock-free text surface. A text is created before it is used, and an operation merges with
/// the engine's own rule, so the relay stores no order and moves no version. The contract carries
/// no session: the transport checks the role and admits the connection, exactly as it does for a
/// command.
impl Texts for LiveRelay {
    fn create(&self, document: &DocumentId, text: &TextId) -> Result<TextState, TextError> {
        let mut state = self.lock();
        if document != &state.document {
            return Err(TextError::Unknown);
        }
        let empty = state.engine.empty();
        Ok(state.texts.entry(text.clone()).or_insert(empty).clone())
    }

    fn apply(&self, document: &DocumentId, text: &TextId, op: &TextOp) -> Result<TextState, TextError> {
        let mut state = self.lock();
        if document != &state.document {
            return Err(TextError::Unknown);
        }
        let current = state.texts.get(text).cloned().ok_or(TextError::Unknown)?;
        let next = state.engine.apply(&current, op);
        state.texts.insert(text.clone(), next.clone());
        Ok(next)
    }

    fn state(&self, document: &DocumentId, text: &TextId) -> Result<TextState, TextError> {
        let state = self.lock();
        if document != &state.document {
            return Err(TextError::Unknown);
        }
        state.texts.get(text).cloned().ok_or(TextError::Unknown)
    }

    fn text(&self, document: &DocumentId, text: &TextId) -> Result<String, TextError> {
        let state = self.lock();
        if document != &state.document {
            return Err(TextError::Unknown);
        }
        let held = state.texts.get(text).ok_or(TextError::Unknown)?;
        Ok(state.engine.text(held))
    }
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
