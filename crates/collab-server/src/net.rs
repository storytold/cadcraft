//! The in-process network: one room and the participant links that speak to it.
//!
//! [`Net`] is the test double and the native wiring shape at once. A participant joins with the
//! [`Peer`] the host resolved and receives an [`Endpoint`]; that endpoint is an
//! [`impl Transport`](cadcraft_collab_client::Transport), so it can be handed to a
//! [`Session`](cadcraft_collab_client::Session) unchanged. `send` submits the request to the room
//! and pushes the answer (and, for a fresh execution, a broadcast for every other endpoint) into
//! the participant's queue. Presence takes a parallel queue: a stamped answer is fanned out to
//! the other windows, and a window that leaves is announced once.
//!
//! Nothing here encodes bytes, dials a socket or authenticates: the host owns that side, resolves
//! the actor and the role, and builds the same [`Peer`]. A closed or left endpoint reports
//! [`TransportError::Closed`](cadcraft_collab_client::TransportError::Closed), so the session keeps
//! the request in its outbox for a reconnect; the room answers the resent identifier from its
//! window.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use cadcraft_collab::Change;
use cadcraft_collab_client::{Incoming, Participant, Transport, TransportError};

use crate::journal::{Entry, Journal, ReplayError};
use crate::room::{Peer, Refusal, RefusalReason, Room, Snapshot};

/// What happened to another participant's presence since the previous call.
#[derive(Clone, Debug, PartialEq)]
pub enum PresenceEvent {
    /// A window joined or moved; the latest answer about it wins.
    Updated(Participant),
    /// A window left on purpose or closed its link.
    Left {
        /// The account behind the window.
        actor: String,
        /// Which window of that account.
        window: String,
    },
}

/// One endpoint's queues.
#[derive(Default)]
struct EndpointState {
    answers: VecDeque<Incoming>,
    presence: VecDeque<PresenceEvent>,
    refusals: VecDeque<Refusal>,
}

/// The room and every endpoint that has not left.
struct Inner {
    room: Room,
    endpoints: BTreeMap<(String, String), EndpointState>,
}

/// A room and its participants inside one process.
pub struct Net {
    inner: Arc<Mutex<Inner>>,
}

impl Net {
    /// A network over `room`, with no participant yet.
    pub fn new(room: Room) -> Self {
        Net { inner: Arc::new(Mutex::new(Inner { room, endpoints: BTreeMap::new() })) }
    }

    /// Admit `peer` and hand it an endpoint. The endpoint starts with the current presence of the
    /// other windows; the snapshot is taken by [`Endpoint::snapshot`] when the caller builds a
    /// replica. A second join under the same actor and window replaces the old endpoint's queues,
    /// as a reconnect replaces a dropped link.
    pub fn join(&self, peer: Peer, now_ms: u64) -> Endpoint {
        let mut inner = lock(&self.inner);
        let handoff = inner.room.visible(now_ms);
        let _ = inner.room.join(peer.clone());
        let mut state = EndpointState::default();
        for participant in handoff {
            state.presence.push_back(PresenceEvent::Updated(participant));
        }
        inner.endpoints.insert(peer.key(), state);
        Endpoint { peer, inner: Arc::clone(&self.inner) }
    }

    /// The room's version, for a health check or a test.
    pub fn version(&self) -> u64 {
        lock(&self.inner).room.version()
    }

    /// The room's drawing and version, for a host that checkpoints or hands a newcomer the state.
    pub fn snapshot(&self) -> Snapshot {
        lock(&self.inner).room.snapshot()
    }

    /// Take the checkpoint and run `write` after the room is unlocked.
    ///
    /// The room is locked only while its drawing is cloned; serialising the snapshot as DXF/DWG
    /// (or posting it to a store) takes as long as it takes and holds nobody else out. A writer
    /// that calls back into this network — to stamp the checkpoint with the current version or to
    /// announce it — is safe, which is what the test pins: the lock is already released.
    pub fn checkpoint<T>(&self, write: impl FnOnce(Snapshot) -> T) -> T {
        let snapshot = self.snapshot();
        write(snapshot)
    }

    /// The journal of committed versions, for a host that persists the tail.
    pub fn journal(&self) -> Journal {
        lock(&self.inner).room.journal().clone()
    }

    /// The change sets committed after `version`, for a replica catching up.
    pub fn since(&self, version: u64) -> Result<Vec<Change>, ReplayError> {
        lock(&self.inner).room.since(version)
    }

    /// The journal entries committed after `version`, for a host that appends them to its store.
    pub fn entries_since(&self, version: u64) -> Result<Vec<Entry>, ReplayError> {
        lock(&self.inner).room.entries_since(version)
    }

    /// The participants still talking, for a host that renders a panel without an endpoint.
    pub fn visible(&self, now_ms: u64) -> Vec<Participant> {
        lock(&self.inner).room.visible(now_ms)
    }
}

/// One participant's end of the network.
///
/// Cloning an endpoint shares the same queues and the same room, so a front end can keep one clone
/// for presence while a [`Session`](cadcraft_collab_client::Session) owns the other.
#[derive(Clone)]
pub struct Endpoint {
    peer: Peer,
    inner: Arc<Mutex<Inner>>,
}

impl Endpoint {
    /// The identity the host resolved for this link.
    pub fn peer(&self) -> &Peer {
        &self.peer
    }

    /// The room's current drawing and version, for a join or a resynchronisation.
    pub fn snapshot(&self) -> Snapshot {
        lock(&self.inner).room.snapshot()
    }

    /// The version the room shows now.
    pub fn version(&self) -> u64 {
        lock(&self.inner).room.version()
    }

    /// Requests the room refused since the last call, oldest first.
    ///
    /// A refusal is not an answer: it moves no version and the session keeps the request in its
    /// outbox until the caller drops it with `Session::refuse`. Keeping it out of the answer
    /// stream means a refusal can never be mistaken for a change set that happened to be empty.
    pub fn refused(&self) -> Vec<Refusal> {
        let mut inner = lock(&self.inner);
        inner.endpoints.get_mut(&self.peer.key()).map(|state| state.refusals.drain(..).collect()).unwrap_or_default()
    }

    /// Presence answers about other windows since the last call, oldest first.
    pub fn presence(&self) -> Vec<PresenceEvent> {
        let mut inner = lock(&self.inner);
        inner.endpoints.get_mut(&self.peer.key()).map(|state| state.presence.drain(..).collect()).unwrap_or_default()
    }

    /// Publish this window's view. The room stamps actor, window and role from the admitted peer
    /// and returns the stamped answer it fans out to the other windows.
    pub fn announce(&self, participant: Participant, now_ms: u64) -> Result<Participant, RefusalReason> {
        let mut inner = lock(&self.inner);
        let stamped = inner.room.announce(&self.peer, participant, now_ms)?;
        let key = self.peer.key();
        for (other, state) in inner.endpoints.iter_mut() {
            if other != &key {
                state.presence.push_back(PresenceEvent::Updated(stamped.clone()));
            }
        }
        Ok(stamped)
    }

    /// Leave the room: the endpoint stops taking requests, its presence goes, and the other
    /// windows are told. Returns whether the room still knew the participant.
    pub fn leave(&self) -> bool {
        let key = self.peer.key();
        let mut inner = lock(&self.inner);
        let removed = inner.endpoints.remove(&key).is_some();
        let known = inner.room.leave(&key.0, &key.1);
        if removed {
            for state in inner.endpoints.values_mut() {
                state.presence.push_back(PresenceEvent::Left { actor: key.0.clone(), window: key.1.clone() });
            }
        }
        known
    }
}

impl Transport for Endpoint {
    fn send(&mut self, id: &str, payload: &str) -> Result<(), TransportError> {
        let key = self.peer.key();
        let mut inner = lock(&self.inner);
        if !inner.endpoints.contains_key(&key) {
            return Err(TransportError::Closed);
        }
        let answer = match inner.room.submit(&self.peer, id, payload) {
            Ok(answer) => answer,
            Err(refusal) => {
                if let Some(state) = inner.endpoints.get_mut(&key) {
                    state.refusals.push_back(refusal);
                }
                return Ok(());
            }
        };
        if let Some(state) = inner.endpoints.get_mut(&key) {
            state.answers.push_back(Incoming { version: answer.version, changes: answer.changes.clone(), request: Some(id.to_owned()) });
        }
        if !answer.replayed {
            for (other, state) in inner.endpoints.iter_mut() {
                if other != &key {
                    state.answers.push_back(Incoming { version: answer.version, changes: answer.changes.clone(), request: None });
                }
            }
        }
        Ok(())
    }

    fn deliver(&mut self, version: u64, changes: &[Change], request: Option<&str>) {
        let mut inner = lock(&self.inner);
        if let Some(state) = inner.endpoints.get_mut(&self.peer.key()) {
            state.answers.push_back(Incoming { version, changes: changes.to_vec(), request: request.map(str::to_owned) });
        }
    }

    fn take(&mut self) -> Vec<Incoming> {
        let mut inner = lock(&self.inner);
        inner.endpoints.get_mut(&self.peer.key()).map(|state| state.answers.drain(..).collect()).unwrap_or_default()
    }
}

fn lock(inner: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    // A panic while one endpoint was answered must not lose the room or the other queues: the
    // structures are consistent when the lock drops, so the poisoned guard is reused.
    inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
