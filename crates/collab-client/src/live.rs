//! The client half of the RFC-0020 live session: the contract's calls over an opaque envelope.
//!
//! `craft-live` (craft-libs#8139) defines the session a relay and an app share: a join with a
//! role and a resume point, opaque scope locks, `submit(Body)` answered with a [`Sequence`], and a
//! tail a joining peer applies to its replica. The relay half lives in
//! `cadcraft-collab-server`; this module is the half a participant runs. It speaks the contract's
//! values and never the socket: a [`LiveLink`] carries [`LiveCall`]s and returns [`LiveAnswer`]s,
//! and the host puts that envelope on its wire exactly as it is (one JSON frame per call).
//!
//! [`LiveClient`] keeps the replica in step through the existing [`Driver`]: a join's tail and
//! every catch-up tail are change-set frames, applied in sequence. The driver never executes a
//! command locally, so a submit answers with the relay's [`Sequence`] and the change set arrives
//! in the tail the client fetches right after. A tail that skips a version, or a replica behind
//! the relay's sequence, is a gap the contract repairs with a snapshot: [`LiveClient::resync`]
//! replaces the replica and the caller joins again from the new version. An answer that is not a
//! change set, or a tail that does not fit the replica, is refused honestly and leaves
//! [`LiveClient::needs_snapshot`] set.
//!
//! Text is the contract's [`Texts`] surface beside the session: [`LiveClient`] carries create,
//! apply and read calls on the same envelope and keeps a local [`TextStore`] for the opaque state,
//! while the resolved string always comes from the relay. A text moves no version and takes no
//! scope lock.
//!
//! Reconnect is the contract's resume: [`LiveClient::resume`] joins under the session the relay
//! minted, keeps the replica identity and the locks, and catches up from the relay's last
//! acknowledged sequence. The envelope, the socket, TLS, tokens and the cabinet endpoint stay on
//! the host's side; this layer only decides what a call is and what the answer means for the
//! replica.

use std::sync::{Mutex, MutexGuard};

use cadcraft_collab::Change;
use cadcraft_doc::Drawing;
use craft_live::{
    Body, DocumentId, ElementId, Entry, Frame, Join, JoinRequest, Joined, Lock, Peer, PeerId, PeerPresence, Presence, PresenceError, RelayId,
    ReplicaId, Role, Scope, Sequence, Session, SessionError, SessionId, TextError, TextId, TextOp, TextState, Texts,
};
use serde::{Deserialize, Serialize};

use crate::driver::{Driver, Status};
use crate::snapshot::SnapshotBytes;
use crate::text::{TextAddress, TextStore, write_text};

/// Why a body handed to the replica is not a change set.
#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    /// The body is not a frame: only the relay's answers carry change sets.
    #[error("this body carries no change set")]
    NotAChangeSet,
    /// The frame does not decode as a change set.
    #[error("the change set does not decode: {0}")]
    Decode(#[from] serde_json::Error),
}

/// The change set a tail entry from the relay carries.
pub fn changes_of(body: &Body) -> Result<Vec<Change>, FrameError> {
    match body {
        Body::Frame(frame) => Ok(serde_json::from_slice(frame.bytes())?),
        _ => Err(FrameError::NotAChangeSet),
    }
}

/// The change sets of a joining peer's tail, oldest first, ready to apply to its replica.
pub fn changes_in_tail(tail: &[Entry]) -> Result<Vec<Change>, FrameError> {
    let mut changes = Vec::new();
    for entry in tail {
        changes.extend(changes_of(&entry.body)?);
    }
    Ok(changes)
}

/// The contract's role on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LiveRole {
    /// May change the document.
    Edit,
    /// May annotate but not change the drawing; the cabinet narrows it to a viewer.
    Comment,
    /// May watch.
    View,
}

impl From<Role> for LiveRole {
    fn from(role: Role) -> Self {
        match role {
            Role::Edit => LiveRole::Edit,
            Role::Comment => LiveRole::Comment,
            Role::View => LiveRole::View,
        }
    }
}

impl From<LiveRole> for Role {
    fn from(role: LiveRole) -> Self {
        match role {
            LiveRole::Edit => Role::Edit,
            LiveRole::Comment => Role::Comment,
            LiveRole::View => Role::View,
        }
    }
}

/// What a [`Body`] is on the wire. The payloads are the command layer's bytes, untouched.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "body", rename_all = "camelCase")]
pub enum LiveBody {
    /// A non-commuting command, sent under a held scope lock.
    Command {
        /// The opaque scope the command runs under.
        scope: String,
        /// The command layer's payload.
        payload: Vec<u8>,
    },
    /// A lock-free text operation.
    Crdt {
        /// The app's kind, not the relay's.
        kind: String,
        /// The operation's payload.
        payload: Vec<u8>,
    },
    /// Bytes the relay never reads.
    Frame {
        /// The frame's bytes.
        bytes: Vec<u8>,
    },
}

impl From<Body> for LiveBody {
    fn from(body: Body) -> Self {
        match body {
            Body::Command { scope, payload } => LiveBody::Command { scope: scope.as_str().to_owned(), payload },
            Body::Crdt { kind, payload } => LiveBody::Crdt { kind, payload },
            Body::Frame(frame) => LiveBody::Frame { bytes: frame.bytes().to_vec() },
        }
    }
}

impl From<&Body> for LiveBody {
    fn from(body: &Body) -> Self {
        match body {
            Body::Command { scope, payload } => LiveBody::Command { scope: scope.as_str().to_owned(), payload: payload.clone() },
            Body::Crdt { kind, payload } => LiveBody::Crdt { kind: kind.clone(), payload: payload.clone() },
            Body::Frame(frame) => LiveBody::Frame { bytes: frame.bytes().to_vec() },
        }
    }
}

impl From<LiveBody> for Body {
    fn from(body: LiveBody) -> Self {
        match body {
            LiveBody::Command { scope, payload } => Body::Command { scope: Scope::new(scope), payload },
            LiveBody::Crdt { kind, payload } => Body::Crdt { kind, payload },
            LiveBody::Frame { bytes } => Body::Frame(Frame::new(bytes)),
        }
    }
}

/// How a call asks to join: fresh, after a version, or under a session the relay already minted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "resume", rename_all = "camelCase")]
pub enum LiveJoin {
    /// A connection with no state of its own.
    New,
    /// A connection with state up to this sequence, asking for the tail.
    After {
        /// The last sequence the caller's state covers.
        sequence: u64,
    },
    /// A reconnecting peer, keyed on its session rather than a socket.
    Session {
        /// The session the relay minted for this participant.
        session: String,
    },
}

/// Somebody else in the document, on the wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LivePeer {
    /// The peer id the relay assigned.
    pub id: String,
    /// The display name the caller chose.
    pub display: String,
    /// What the peer may do.
    pub role: LiveRole,
    /// Where they are working, when the app can say.
    pub at: Option<String>,
}

impl From<Peer> for LivePeer {
    fn from(peer: Peer) -> Self {
        LivePeer { id: peer.id.as_str().to_owned(), display: peer.display, role: peer.role.into(), at: peer.at }
    }
}

impl From<LivePeer> for Peer {
    fn from(peer: LivePeer) -> Self {
        Peer { id: PeerId::new(peer.id), display: peer.display, role: peer.role.into(), at: peer.at }
    }
}

/// One peer's latest ephemeral value on the wire. Presence never enters the sequence, the journal
/// or a snapshot: the relay keeps one value per peer and kind and nothing else.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LivePresence {
    /// Who the value belongs to.
    pub peer: LivePeer,
    /// The kind the app chose (the contract's `cursor`, `selection`, `camera`, or its own).
    pub kind: String,
    /// The app's bytes, untouched by the relay.
    pub payload: Vec<u8>,
}

impl From<PeerPresence> for LivePresence {
    fn from(presence: PeerPresence) -> Self {
        LivePresence { peer: presence.peer.into(), kind: presence.kind, payload: presence.payload }
    }
}

impl From<LivePresence> for PeerPresence {
    fn from(presence: LivePresence) -> Self {
        PeerPresence { peer: presence.peer.into(), kind: presence.kind, payload: presence.payload }
    }
}

/// One sequenced operation on the wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveEntry {
    /// Its position in the relay's sequence.
    pub sequence: u64,
    /// What the operation carries.
    pub body: LiveBody,
}

impl From<&Entry> for LiveEntry {
    fn from(entry: &Entry) -> Self {
        LiveEntry { sequence: entry.sequence.0, body: LiveBody::from(&entry.body) }
    }
}

impl From<LiveEntry> for Entry {
    fn from(entry: LiveEntry) -> Self {
        Entry { sequence: Sequence(entry.sequence), body: entry.body.into() }
    }
}

/// A scope lock the relay holds for a session, on the wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveLock {
    /// The opaque scope.
    pub scope: String,
    /// The session holding it.
    pub session: String,
    /// How long it is still held.
    pub expires_in_ms: u64,
}

impl From<Lock> for LiveLock {
    fn from(lock: Lock) -> Self {
        LiveLock { scope: lock.scope.as_str().to_owned(), session: lock.session.as_str().to_owned(), expires_in_ms: lock.expires_in_ms }
    }
}

impl From<LiveLock> for Lock {
    fn from(lock: LiveLock) -> Self {
        Lock { scope: Scope::new(lock.scope), session: SessionId::new(lock.session), expires_in_ms: lock.expires_in_ms }
    }
}

/// One character position on the wire. The element id is the causal name the engine merges by,
/// never a byte offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveElement {
    /// The replica that authored the character.
    pub replica: u64,
    /// The author's own counter.
    pub counter: u64,
}

impl From<ElementId> for LiveElement {
    fn from(id: ElementId) -> Self {
        LiveElement { replica: id.replica.0, counter: id.counter }
    }
}

impl From<LiveElement> for ElementId {
    fn from(element: LiveElement) -> Self {
        ElementId { replica: ReplicaId(element.replica), counter: element.counter }
    }
}

/// One `craft_live::TextOp` on the wire. An insert carries one scalar; a multi-character edit is a
/// run of these, so the engine's causal merge applies unchanged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum LiveTextOp {
    /// One character inserted after another element (or at the start).
    Insert {
        /// The character's causal name.
        id: LiveElement,
        /// The element it follows; `None` is the start of the text.
        after: Option<LiveElement>,
        /// One scalar.
        text: String,
    },
    /// One character tombstoned.
    Delete {
        /// The character's causal name.
        id: LiveElement,
    },
}

impl LiveTextOp {
    /// The wire form of one contract operation.
    pub fn of(op: &TextOp) -> LiveTextOp {
        match *op {
            TextOp::Insert { id, after, text } => LiveTextOp::Insert { id: id.into(), after: after.map(LiveElement::from), text: text.to_string() },
            TextOp::Delete { id } => LiveTextOp::Delete { id: id.into() },
        }
    }

    /// The contract operation, or why the wire form is not one.
    pub fn to_op(&self) -> Result<TextOp, String> {
        match self {
            LiveTextOp::Insert { id, after, text } => {
                let mut scalars = text.chars();
                let scalar = scalars.next().ok_or_else(|| "an inserted text is one scalar".to_owned())?;
                if scalars.next().is_some() {
                    return Err("an inserted text is one scalar".to_owned());
                }
                Ok(TextOp::Insert { id: (*id).into(), after: after.map(ElementId::from), text: scalar })
            }
            LiveTextOp::Delete { id } => Ok(TextOp::Delete { id: (*id).into() }),
        }
    }
}

/// A contract error on the wire. It never carries a payload or a token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "camelCase")]
pub enum LiveError {
    /// No live backend is connected.
    Absent,
    /// The relay never minted this session, or it left.
    UnknownSession,
    /// The requested sequence is ahead of the relay's counter.
    SequenceAhead,
    /// Another session holds the scope.
    Locked {
        /// The scope.
        scope: String,
        /// The holder's peer id.
        holder: String,
    },
    /// The command needs its scope locked by this session first.
    LockRequired {
        /// The scope.
        scope: String,
    },
    /// The connection may watch but not write.
    ReadOnly,
    /// The relay or the link refused the call for another reason.
    Invalid {
        /// A sentence for the status bar; it never carries a payload.
        message: String,
    },
}

impl From<SessionError> for LiveError {
    fn from(error: SessionError) -> Self {
        match error {
            SessionError::Absent => LiveError::Absent,
            SessionError::UnknownSession => LiveError::UnknownSession,
            SessionError::SequenceAhead => LiveError::SequenceAhead,
            SessionError::Locked { scope, holder } => LiveError::Locked { scope: scope.as_str().to_owned(), holder: holder.as_str().to_owned() },
            SessionError::LockRequired(scope) => LiveError::LockRequired { scope: scope.as_str().to_owned() },
            SessionError::ReadOnly => LiveError::ReadOnly,
            SessionError::Invalid(message) => LiveError::Invalid { message },
        }
    }
}

impl From<LiveError> for SessionError {
    fn from(error: LiveError) -> Self {
        match error {
            LiveError::Absent => SessionError::Absent,
            LiveError::UnknownSession => SessionError::UnknownSession,
            LiveError::SequenceAhead => SessionError::SequenceAhead,
            LiveError::Locked { scope, holder } => SessionError::Locked { scope: Scope::new(scope), holder: PeerId::new(holder) },
            LiveError::LockRequired { scope } => SessionError::LockRequired(Scope::new(scope)),
            LiveError::ReadOnly => SessionError::ReadOnly,
            LiveError::Invalid { message } => SessionError::Invalid(message),
        }
    }
}

/// One contract call, as the host puts it on its wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "camelCase")]
pub enum LiveCall {
    /// Enter the document.
    Join {
        /// The document the relay serves.
        document: String,
        /// The display name to show.
        display: String,
        /// What this participant may do.
        role: LiveRole,
        /// Where to resume from.
        resume: LiveJoin,
    },
    /// Take a scope lock.
    Acquire {
        /// The document.
        document: String,
        /// The session.
        session: String,
        /// The scope.
        scope: String,
        /// How long to hold it.
        ttl_ms: u64,
    },
    /// Extend a held scope lock.
    Refresh {
        /// The document.
        document: String,
        /// The session.
        session: String,
        /// The scope.
        scope: String,
        /// How long to hold it from now.
        ttl_ms: u64,
    },
    /// Drop a scope lock.
    Release {
        /// The document.
        document: String,
        /// The session.
        session: String,
        /// The scope.
        scope: String,
    },
    /// Submit one operation.
    Submit {
        /// The document.
        document: String,
        /// The session.
        session: String,
        /// What to sequence.
        body: LiveBody,
    },
    /// Drop the connection; presence and locks go, the sequence stays.
    Leave {
        /// The document.
        document: String,
        /// The session.
        session: String,
    },
    /// Replace this peer's ephemeral value for one kind.
    Publish {
        /// The document.
        document: String,
        /// The session.
        session: String,
        /// The kind the app chose.
        kind: String,
        /// The app's bytes, untouched by the relay.
        payload: Vec<u8>,
    },
    /// Everyone's latest ephemeral values.
    Presence {
        /// The document.
        document: String,
    },
    /// Drop this peer's ephemeral values; the session and the sequence stay.
    LeavePresence {
        /// The document.
        document: String,
        /// The session.
        session: String,
    },
    /// Create a text before its first operation.
    CreateText {
        /// The document.
        document: String,
        /// The session, which the relay admits as the author.
        session: String,
        /// The text's address id.
        text: String,
    },
    /// Merge one lock-free character operation; the reply is the resolved string.
    ApplyText {
        /// The document.
        document: String,
        /// The session, which the relay admits as the author.
        session: String,
        /// The text's address id.
        text: String,
        /// The operation, named causally.
        operation: LiveTextOp,
    },
    /// Read a text's resolved string.
    ReadText {
        /// The document.
        document: String,
        /// The session.
        session: String,
        /// The text's address id.
        text: String,
    },
}

impl LiveCall {
    /// The bytes of one call, for the host's wire.
    pub fn encode(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(self)
    }

    /// Decode one call; an unknown tag or shape is a protocol error, not a guess.
    pub fn decode(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        serde_json::from_slice(bytes)
    }
}

/// The relay's answer to one contract call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "camelCase")]
pub enum LiveAnswer {
    /// The relay admitted the session.
    Joined {
        /// The session the relay minted or resumed.
        session: String,
        /// Who this participant is.
        peer: LivePeer,
        /// The relay serving the document.
        relay: String,
        /// The persistent counter after the last operation the caller may apply.
        sequence: u64,
        /// The replica identity the relay granted.
        replica: u64,
        /// Whether this was a reconnect.
        resumed: bool,
        /// Operations after the caller's state, oldest first.
        tail: Vec<LiveEntry>,
        /// Locks the session still holds.
        locks: Vec<LiveLock>,
    },
    /// A lock was taken or refreshed.
    Lock {
        /// The scope.
        scope: String,
        /// The session holding it.
        session: String,
        /// How long it is still held.
        expires_in_ms: u64,
    },
    /// A submitted operation was sequenced.
    Sequence {
        /// Its durable position.
        sequence: u64,
    },
    /// Everyone's latest ephemeral values, oldest peer first as the relay reports them.
    Presence {
        /// One value per peer and kind.
        peers: Vec<LivePresence>,
    },
    /// A text's resolved string after a create/apply/read. The opaque `TextState` never crosses the
    /// wire: the engine merges the operations, and only the reading is shared.
    Text {
        /// The whole text as the relay's engine reads it.
        text: String,
    },
    /// The call did not need an answer payload.
    Done,
    /// The relay refused the call.
    Refused {
        /// Why.
        error: LiveError,
    },
}

impl LiveAnswer {
    /// The bytes of one answer, for the host's wire.
    pub fn encode(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(self)
    }

    /// Decode one answer; an unknown tag or shape is a protocol error, not a guess.
    pub fn decode(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        serde_json::from_slice(bytes)
    }
}

/// Why a [`LiveLink`] could not carry a call.
///
/// A browser's socket answers asynchronously: the call is written now and the answer arrives in a
/// later event. [`LiveLink::call`] is synchronous, so such a host reports [`LiveLinkError::pending`]
/// and the app retries the same call on its next beat. The room keeps every call it has not
/// answered, so retrying is safe; a closed link is an ordinary error instead.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the live link is closed: {0}")]
pub struct LiveLinkError(pub String);

/// The sentence a browser host returns while the relay has not answered yet. It never reaches the
/// user: the room turns it into [`RoomError::Pending`](crate::RoomError::Pending), which the app
/// retries instead of reporting.
const PENDING: &str = "the host has not answered this call yet";

impl LiveLinkError {
    /// The host wrote the call and has not received its answer yet; retry the same call later.
    pub fn pending() -> Self {
        LiveLinkError(PENDING.to_owned())
    }

    /// Whether this is a wait for an answer, not a failed link.
    pub fn is_pending(&self) -> bool {
        self.0 == PENDING
    }
}

/// The host's side of the envelope: carry one call and return one answer.
///
/// A socket, a browser callback and an in-process relay all implement this. The host owns the
/// frame, the encoding, the handshake and the reconnect; the client owns what a call means for
/// the replica, so the driver is testable without a wire.
pub trait LiveLink {
    /// Carry one call to the relay and return its answer.
    fn call(&mut self, call: LiveCall) -> Result<LiveAnswer, LiveLinkError>;

    /// Take the snapshot the host sent ahead of a join answer, when it sent one.
    ///
    /// A host that frames snapshots on the wire collects their chunks and hands the assembled
    /// bytes here; a link without a snapshot frame keeps the default of no snapshot.
    fn take_snapshot(&mut self) -> Option<SnapshotBytes> {
        None
    }
}

/// A boxed link is a link, so an app can hand its own transport to a session that does not name
/// it (a socket on the desktop, the browser's link on the web).
impl LiveLink for Box<dyn LiveLink> {
    fn call(&mut self, call: LiveCall) -> Result<LiveAnswer, LiveLinkError> {
        (**self).call(call)
    }

    fn take_snapshot(&mut self) -> Option<SnapshotBytes> {
        (**self).take_snapshot()
    }
}

/// A participant's half of the live session: the contract's calls and the replica under them.
///
/// Joining admits the session and applies the relay's tail to the replica; submitting returns the
/// relay's sequence and then catches the replica up through the resume tail; a gap is reported by
/// [`LiveClient::needs_snapshot`] so the host takes a snapshot and calls [`LiveClient::resync`].
/// The tail handed back by [`Session::join`] is already applied: it reports what moved, it is not
/// meant to be applied a second time.
pub struct LiveClient<L: LiveLink> {
    state: Mutex<State<L>>,
}

struct State<L> {
    link: L,
    document: DocumentId,
    driver: Driver,
    session: Option<SessionId>,
    replica: Option<ReplicaId>,
    display: String,
    role: Role,
    /// The replica could not be caught up from the tail; only a snapshot repairs it.
    needs_snapshot: bool,
    /// Why the last call could not reach the relay, when it could not. The contract's
    /// [`SessionError`] has no word for a dead link, so the app reads this to decide to
    /// reconnect instead of treating the refusal as the relay's.
    link_error: Option<String>,
    /// The host wrote the last call and its answer had not arrived: the app retries instead of
    /// reconnecting.
    link_pending: bool,
    /// This replica's mirror of the text surface. The relay is authoritative for the resolved
    /// string; this store only answers `state`, which the contract keeps local to a replica.
    texts: TextStore,
}

impl<L: LiveLink> LiveClient<L> {
    /// A client with a replica that shows `drawing` at `version` and no session yet.
    pub fn new(link: L, document: DocumentId, drawing: Drawing, version: u64) -> Self {
        LiveClient::with_state(link, document, drawing, version, None)
    }

    /// A client that reconnects under `session`, with a replica that shows `drawing` at `version`.
    ///
    /// The replica version is the caller's snapshot: a resume whose tail starts beyond it is a
    /// gap, and [`LiveClient::needs_snapshot`] says so instead of pretending to have caught up.
    pub fn resume(link: L, document: DocumentId, drawing: Drawing, version: u64, session: SessionId) -> Self {
        LiveClient::with_state(link, document, drawing, version, Some(session))
    }

    fn with_state(link: L, document: DocumentId, drawing: Drawing, version: u64, session: Option<SessionId>) -> Self {
        let texts = TextStore::new(document.clone());
        LiveClient {
            state: Mutex::new(State {
                link,
                document,
                driver: Driver::new(drawing, version),
                session,
                replica: None,
                display: String::new(),
                role: Role::View,
                needs_snapshot: false,
                link_error: None,
                link_pending: false,
                texts,
            }),
        }
    }

    /// Write a string the relay's engine resolved into the replica, without moving its version.
    ///
    /// The text surface is lock-free: this mirrors the reading into the drawing's addressed field
    /// (an mtext's contents or an attribute's value) so the window and the replica agree on the
    /// characters, while the ordered change set stays what carries geometry and style.
    pub fn mirror_text(&self, address: &TextAddress, resolved: &str) -> Result<(), TextError> {
        let mut state = self.lock();
        state.texts.bind(&state.document)?;
        write_text(state.driver.drawing_mut(), address, resolved)
    }

    /// The version the replica shows.
    pub fn version(&self) -> u64 {
        self.lock().driver.version()
    }

    /// The replica.
    pub fn drawing(&self) -> Drawing {
        self.lock().driver.drawing().clone()
    }

    /// The state a sync indicator shows.
    pub fn status(&self) -> Status {
        self.lock().driver.status()
    }

    /// The session the relay admitted, once there is one.
    pub fn session(&self) -> Option<SessionId> {
        self.lock().session.clone()
    }

    /// The replica identity the relay granted, once there is one.
    pub fn replica(&self) -> Option<ReplicaId> {
        self.lock().replica
    }

    /// Whether the replica cannot be used until a snapshot replaces it.
    pub fn needs_snapshot(&self) -> bool {
        let state = self.lock();
        state.needs_snapshot || state.driver.needs_snapshot()
    }

    /// Why the last call could not reach the relay, until a call answers again.
    pub fn link_error(&self) -> Option<String> {
        self.lock().link_error.clone()
    }

    /// Whether the host is still waiting for the answer to the last call. The room turns this into
    /// [`RoomError::Pending`](crate::RoomError::Pending), and the app retries its beat.
    pub fn link_pending(&self) -> bool {
        self.lock().link_pending
    }

    /// Replace the replica after a gap; the caller joins again from `version`.
    pub fn resync(&self, drawing: Drawing, version: u64) {
        let mut state = self.lock();
        state.driver.resync(drawing, version);
        state.needs_snapshot = false;
    }

    /// Fetch the tail the relay handed out since the last one and apply it to the replica.
    ///
    /// This is the app's beat: after another participant submits, a client sees the change set
    /// here. It returns the version the replica reached, or why the catch-up failed.
    pub fn catch_up(&self) -> Result<u64, SessionError> {
        self.lock().catch_up_locked()
    }

    fn lock(&self) -> MutexGuard<'_, State<L>> {
        // A panic in one call must not take the replica down with the lock: the state is
        // consistent when the guard drops, so the poisoned one is reused.
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl<L: LiveLink> Session for LiveClient<L> {
    fn join(&self, document: &DocumentId, request: &JoinRequest) -> Result<Joined, SessionError> {
        let mut state = self.lock();
        state.same_document(document)?;
        let resume = match &request.resume {
            Join::Session(session) => {
                state.admit(session)?;
                LiveJoin::Session { session: session.as_str().to_owned() }
            }
            // A fresh join is anchored on the replica, not on a sequence the caller names: the
            // tail has to start at the version this client actually shows.
            Join::New | Join::After(_) => LiveJoin::After { sequence: state.driver.version() },
        };
        state.display = request.display.clone();
        state.role = request.role;
        let call = LiveCall::Join { document: document.as_str().to_owned(), display: request.display.clone(), role: request.role.into(), resume };
        let answer = state.call(call)?;
        let joined = match state.admit_join(answer) {
            Ok(joined) => joined,
            Err(error) => {
                // A refusal here means the relay cannot serve this replica from where it stands:
                // the journal does not reach it, or it is ahead. Only an unknown session is a
                // connection fact, not a replica fact.
                if !matches!(error, SessionError::UnknownSession) {
                    state.needs_snapshot = true;
                }
                return Err(error);
            }
        };
        state.session = Some(joined.session.clone());
        state.replica = Some(joined.replica);
        state.take_snapshot()?;
        state.apply_tail(&joined.tail)?;
        state.reach(joined.sequence)?;
        Ok(joined)
    }

    fn acquire(&self, document: &DocumentId, session: &SessionId, scope: &Scope, ttl_ms: u64) -> Result<Lock, SessionError> {
        let mut state = self.lock();
        state.same_document(document)?;
        state.admit(session)?;
        let call = LiveCall::Acquire {
            document: document.as_str().to_owned(),
            session: session.as_str().to_owned(),
            scope: scope.as_str().to_owned(),
            ttl_ms,
        };
        lock_from(state.call(call)?)
    }

    fn refresh(&self, document: &DocumentId, session: &SessionId, scope: &Scope, ttl_ms: u64) -> Result<Lock, SessionError> {
        let mut state = self.lock();
        state.same_document(document)?;
        state.admit(session)?;
        let call = LiveCall::Refresh {
            document: document.as_str().to_owned(),
            session: session.as_str().to_owned(),
            scope: scope.as_str().to_owned(),
            ttl_ms,
        };
        lock_from(state.call(call)?)
    }

    fn release(&self, document: &DocumentId, session: &SessionId, scope: &Scope) -> Result<(), SessionError> {
        let mut state = self.lock();
        state.same_document(document)?;
        state.admit(session)?;
        let call =
            LiveCall::Release { document: document.as_str().to_owned(), session: session.as_str().to_owned(), scope: scope.as_str().to_owned() };
        done_from(state.call(call)?)
    }

    fn submit(&self, document: &DocumentId, session: &SessionId, body: Body) -> Result<Sequence, SessionError> {
        let mut state = self.lock();
        state.same_document(document)?;
        state.admit(session)?;
        let call = LiveCall::Submit { document: document.as_str().to_owned(), session: session.as_str().to_owned(), body: body.into() };
        let answer = state.call(call)?;
        match answer {
            LiveAnswer::Sequence { sequence } => {
                // The command is durable at `sequence`; the change set arrives in the tail. A
                // failed catch-up does not un-commit it: `needs_snapshot` and the status say what
                // the replica needs, and the caller still owns the sequence.
                let _ = state.catch_up_locked();
                Ok(Sequence(sequence))
            }
            LiveAnswer::Refused { error } => Err(error.into()),
            other => Err(SessionError::Invalid(format!("the relay answered a submit with {other:?}"))),
        }
    }

    fn leave(&self, document: &DocumentId, session: &SessionId) -> Result<(), SessionError> {
        let mut state = self.lock();
        state.same_document(document)?;
        state.admit(session)?;
        let call = LiveCall::Leave { document: document.as_str().to_owned(), session: session.as_str().to_owned() };
        done_from(state.call(call)?)?;
        state.session = None;
        state.replica = None;
        state.needs_snapshot = false;
        state.driver.disconnected();
        Ok(())
    }
}

/// Presence over the same envelope: ephemeral values published and read for the admitted session.
///
/// A link failure or a wrong document has no word of its own in [`PresenceError`], so it is
/// reported as `Absent`: the caller reconnects and tries again, exactly as for a missing relay.
impl<L: LiveLink> Presence for LiveClient<L> {
    fn publish(&self, document: &DocumentId, session: &SessionId, kind: &str, payload: Vec<u8>) -> Result<(), PresenceError> {
        let mut state = self.lock();
        if state.same_document(document).is_err() {
            return Err(PresenceError::Absent);
        }
        if state.admit(session).is_err() {
            return Err(PresenceError::UnknownSession);
        }
        let call = LiveCall::Publish { document: document.as_str().to_owned(), session: session.as_str().to_owned(), kind: kind.to_owned(), payload };
        match state.call(call) {
            Ok(LiveAnswer::Done) => Ok(()),
            Ok(LiveAnswer::Refused { error }) => Err(presence_error(error)),
            Ok(_) => Err(PresenceError::UnknownSession),
            Err(_) => Err(PresenceError::Absent),
        }
    }

    fn snapshot(&self, document: &DocumentId) -> Result<Vec<PeerPresence>, PresenceError> {
        let mut state = self.lock();
        if state.same_document(document).is_err() {
            return Err(PresenceError::Absent);
        }
        match state.call(LiveCall::Presence { document: document.as_str().to_owned() }) {
            Ok(LiveAnswer::Presence { peers }) => Ok(peers.into_iter().map(PeerPresence::from).collect()),
            Ok(LiveAnswer::Refused { error }) => Err(presence_error(error)),
            Ok(_) => Err(PresenceError::UnknownSession),
            Err(_) => Err(PresenceError::Absent),
        }
    }

    fn leave(&self, document: &DocumentId, session: &SessionId) -> Result<(), PresenceError> {
        let mut state = self.lock();
        if state.same_document(document).is_err() {
            return Err(PresenceError::Absent);
        }
        if state.admit(session).is_err() {
            return Err(PresenceError::UnknownSession);
        }
        let call = LiveCall::LeavePresence { document: document.as_str().to_owned(), session: session.as_str().to_owned() };
        match state.call(call) {
            Ok(LiveAnswer::Done) => Ok(()),
            Ok(LiveAnswer::Refused { error }) => Err(presence_error(error)),
            Ok(_) => Err(PresenceError::UnknownSession),
            Err(_) => Err(PresenceError::Absent),
        }
    }
}

/// The lock-free text surface over the same envelope. Only an editor writes it: the relay's
/// transport checks the admitted session's role, and a viewer's call is refused there. The client
/// mirrors the operations it authors, so `state` stays meaningful locally; `text` is the relay's
/// reading, which is the authority for the resolved string.
impl<L: LiveLink> Texts for LiveClient<L> {
    fn create(&self, document: &DocumentId, text: &TextId) -> Result<TextState, TextError> {
        let mut state = self.lock();
        state.texts.bind(document)?;
        let session = state.session.clone().ok_or(TextError::Absent)?;
        let call =
            LiveCall::CreateText { document: document.as_str().to_owned(), session: session.as_str().to_owned(), text: text.as_str().to_owned() };
        match state.text_call(call)? {
            LiveAnswer::Done => state.texts.ensure(text),
            LiveAnswer::Refused { error } => Err(text_error(error)),
            _ => Err(TextError::Invalid),
        }
    }

    fn apply(&self, document: &DocumentId, text: &TextId, op: &TextOp) -> Result<TextState, TextError> {
        let mut state = self.lock();
        state.texts.bind(document)?;
        let session = state.session.clone().ok_or(TextError::Absent)?;
        let call = LiveCall::ApplyText {
            document: document.as_str().to_owned(),
            session: session.as_str().to_owned(),
            text: text.as_str().to_owned(),
            operation: LiveTextOp::of(op),
        };
        match state.text_call(call)? {
            LiveAnswer::Text { .. } => {
                // A text the relay already held is created locally by the first operation this
                // replica applies: the mirror holds the operations it saw, not the whole history.
                state.texts.ensure(text)?;
                state.texts.merge_op(text, op)
            }
            LiveAnswer::Refused { error } => Err(text_error(error)),
            _ => Err(TextError::Invalid),
        }
    }

    fn state(&self, document: &DocumentId, text: &TextId) -> Result<TextState, TextError> {
        let state = self.lock();
        state.texts.bind(document)?;
        state.texts.snapshot(text).ok_or(TextError::Unknown)
    }

    fn text(&self, document: &DocumentId, text: &TextId) -> Result<String, TextError> {
        let mut state = self.lock();
        state.texts.bind(document)?;
        let session = state.session.clone().ok_or(TextError::Absent)?;
        let call =
            LiveCall::ReadText { document: document.as_str().to_owned(), session: session.as_str().to_owned(), text: text.as_str().to_owned() };
        match state.text_call(call)? {
            LiveAnswer::Text { text } => Ok(text),
            LiveAnswer::Refused { error } => Err(text_error(error)),
            _ => Err(TextError::Invalid),
        }
    }
}

/// A transport failure has no text word of its own: the caller reconnects, exactly as for a
/// missing relay. A refusal the relay did not name as an unknown text is the engine's rejection.
fn text_transport(error: SessionError) -> TextError {
    match error {
        SessionError::Absent | SessionError::UnknownSession => TextError::Absent,
        _ => TextError::Invalid,
    }
}

fn text_error(error: LiveError) -> TextError {
    match error {
        LiveError::Absent | LiveError::UnknownSession => TextError::Absent,
        LiveError::Invalid { message } if message.starts_with("unknown") => TextError::Unknown,
        _ => TextError::Invalid,
    }
}

/// The contract's presence errors carry no reason beyond "absent" and "unknown session".
fn presence_error(error: LiveError) -> PresenceError {
    match error {
        LiveError::Absent => PresenceError::Absent,
        _ => PresenceError::UnknownSession,
    }
}

impl<L: LiveLink> State<L> {
    fn same_document(&self, document: &DocumentId) -> Result<(), SessionError> {
        if &self.document == document {
            Ok(())
        } else {
            Err(SessionError::Invalid(format!("this client serves `{}`, not `{document}`", self.document)))
        }
    }

    fn admit(&self, session: &SessionId) -> Result<(), SessionError> {
        match &self.session {
            Some(known) if known == session => Ok(()),
            _ => Err(SessionError::UnknownSession),
        }
    }

    /// One text call; a dead link is `Absent` to the text contract, which has no word for it.
    fn text_call(&mut self, call: LiveCall) -> Result<LiveAnswer, TextError> {
        self.call(call).map_err(text_transport)
    }

    fn call(&mut self, call: LiveCall) -> Result<LiveAnswer, SessionError> {
        match self.link.call(call) {
            Ok(answer) => {
                self.link_error = None;
                self.link_pending = false;
                Ok(answer)
            }
            // `Absent` is the contract's word for "no live backend is connected"; the reason
            // stays here for the app, which reconnects instead of reporting a relay refusal. A
            // browser host that has only written the call is not a dead link: the room reports the
            // wait and the app retries the same beat.
            Err(error) => {
                self.link_pending = error.is_pending();
                self.link_error = (!self.link_pending).then(|| error.to_string());
                Err(SessionError::Absent)
            }
        }
    }

    /// Turn a join answer into the contract's value, holding a refusal to the caller.
    fn admit_join(&mut self, answer: LiveAnswer) -> Result<Joined, SessionError> {
        match answer {
            LiveAnswer::Joined { session, peer, relay, sequence, replica, resumed, tail, locks } => Ok(Joined {
                session: SessionId::new(session),
                peer: peer.into(),
                relay: RelayId::new(relay),
                sequence: Sequence(sequence),
                replica: ReplicaId(replica),
                resumed,
                tail: tail.into_iter().map(Entry::from).collect(),
                locks: locks.into_iter().map(Lock::from).collect(),
            }),
            LiveAnswer::Refused { error } => Err(error.into()),
            other => Err(SessionError::Invalid(format!("the relay answered a join with {other:?}"))),
        }
    }

    /// Replace the replica with a snapshot the host framed beside the join answer. The snapshot's
    /// bytes are the change set from an empty drawing, so the adapter needs no file codec; the
    /// tail that follows the answer starts at the snapshot's version.
    fn take_snapshot(&mut self) -> Result<(), SessionError> {
        let Some(snapshot) = self.link.take_snapshot() else { return Ok(()) };
        let changes: Vec<Change> = match serde_json::from_slice(&snapshot.bytes) {
            Ok(changes) => changes,
            Err(error) => {
                self.needs_snapshot = true;
                return Err(SessionError::Invalid(format!("the snapshot's change set does not decode: {error}")));
            }
        };
        let mut drawing = Drawing::new_metric();
        if let Err(error) = cadcraft_collab::apply(&mut drawing, &changes) {
            self.needs_snapshot = true;
            return Err(SessionError::Invalid(format!("the snapshot does not apply: {error}")));
        }
        self.driver.resync(drawing, snapshot.version);
        self.needs_snapshot = false;
        Ok(())
    }

    /// Apply a tail in sequence; a body that is not a change set, or a change set that does not
    /// fit, leaves the replica unusable until a snapshot.
    fn apply_tail(&mut self, tail: &[Entry]) -> Result<(), SessionError> {
        for entry in tail {
            let changes = match changes_of(&entry.body) {
                Ok(changes) => changes,
                Err(error) => {
                    self.needs_snapshot = true;
                    return Err(SessionError::Invalid(format!("the relay's tail is not a change set: {error}")));
                }
            };
            if let Err(error) = self.driver.answer(entry.sequence.0, &changes, None) {
                self.needs_snapshot = true;
                return Err(SessionError::Invalid(format!("the relay's tail does not fit the replica: {error}")));
            }
        }
        Ok(())
    }

    /// The replica must have reached the relay's sequence; anything short of it is a gap a
    /// snapshot repairs, not a state to report as caught up.
    fn reach(&mut self, sequence: Sequence) -> Result<(), SessionError> {
        if self.driver.version() == sequence.0 {
            self.needs_snapshot = false;
            return Ok(());
        }
        self.needs_snapshot = true;
        Err(SessionError::Invalid(format!("the replica is at version {}, the relay at {}: a snapshot is needed", self.driver.version(), sequence.0)))
    }

    /// Resume the admitted session and apply the tail it hands out.
    fn catch_up_locked(&mut self) -> Result<u64, SessionError> {
        let Some(session) = &self.session else {
            return Err(SessionError::UnknownSession);
        };
        let call = LiveCall::Join {
            document: self.document.as_str().to_owned(),
            display: self.display.clone(),
            role: self.role.into(),
            resume: LiveJoin::Session { session: session.as_str().to_owned() },
        };
        let answer = self.call(call)?;
        let joined = match self.admit_join(answer) {
            Ok(joined) => joined,
            Err(SessionError::UnknownSession) => {
                // The relay restarted or forgot the session: a fresh join mints another one.
                self.session = None;
                self.replica = None;
                return Err(SessionError::UnknownSession);
            }
            Err(error) => {
                // The relay cannot serve the tail from where this replica stands.
                self.needs_snapshot = true;
                return Err(error);
            }
        };
        self.take_snapshot()?;
        self.apply_tail(&joined.tail)?;
        self.reach(joined.sequence)?;
        Ok(joined.sequence.0)
    }
}

fn lock_from(answer: LiveAnswer) -> Result<Lock, SessionError> {
    match answer {
        LiveAnswer::Lock { scope, session, expires_in_ms } => Ok(Lock { scope: Scope::new(scope), session: SessionId::new(session), expires_in_ms }),
        LiveAnswer::Refused { error } => Err(error.into()),
        other => Err(SessionError::Invalid(format!("the relay answered a lock call with {other:?}"))),
    }
}

fn done_from(answer: LiveAnswer) -> Result<(), SessionError> {
    match answer {
        LiveAnswer::Done => Ok(()),
        LiveAnswer::Refused { error } => Err(error.into()),
        other => Err(SessionError::Invalid(format!("the relay answered a release with {other:?}"))),
    }
}
