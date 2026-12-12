//! The app's beat over the contract: join, feed, pump and presence without a UI.
//!
//! [`LiveRoom`] owns one [`LiveClient`] and what a participant's half of a session needs. A
//! [`LiveRoom::tick`] catches the replica up from the relay's tail, publishes presence and
//! submits the drawing's difference as one ordered change set under a scope lock; the caller
//! adopts the drawing the replica shows.
//!
//! Entity, block and constraint changes ride the contract now; table records, the shared header
//! and the active layout wait for the engine's registry, because a diff from a replica alone
//! cannot tell a rename from a delete and a create — and that pair would cascade a layer's
//! objects away. A tick that sees such a change reports [`Waiting::Tables`] and sends nothing,
//! as does an entity on a layer the replica lacks.
//!
//! Reconnect is the contract's resume: a new room under the relay's session applies the tail
//! after the replica's version. A replica the journal no longer serves asks for a snapshot:
//! [`LiveRoom::resync`] replaces it and joins again. Nothing here names a socket or a frame.

use std::collections::BTreeMap;

use cadcraft_collab::{Change, TableRegistry, TableRenames, diff_all};
use cadcraft_doc::Drawing;
use craft_live::{Body, DocumentId, Join, JoinRequest, PeerPresence, Presence, Role, Scope, Session, SessionError, SessionId};

use crate::driver::Status;
use crate::live::{LiveClient, LiveLink};

/// The scope every drawing command runs under: one participant edits the drawing at a time.
///
/// The engine has no operation-level scopes yet, so the room asks for the whole drawing rather
/// than guess that two commands commute. Narrower scopes are the engine's to choose later.
pub const DRAWING_SCOPE: &str = "drawing";

/// How long a room's scope lock is taken for; every tick refreshes it while the room feeds.
pub const LOCK_TTL_MS: u64 = 60_000;

/// Why a room step could not run.
#[derive(Debug, PartialEq, Eq)]
pub enum RoomError {
    /// The link is gone: build a new room with [`LiveRoom::resume`].
    Link(String),
    /// The relay refused the call; the status word says which.
    Contract(SessionError),
    /// The relay no longer knows the session; the caller joins fresh and takes a snapshot.
    SessionGone,
    /// The replica cannot be served from the journal; the caller takes a snapshot and resyncs.
    Snapshot,
    /// The two drawings could not be compared.
    Diff(String),
}

impl std::fmt::Display for RoomError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RoomError::Link(message) => write!(f, "the live link: {message}"),
            RoomError::Contract(error) => write!(f, "the relay refused the call: {error}"),
            RoomError::SessionGone => f.write_str("the relay no longer knows this session"),
            RoomError::Snapshot => f.write_str("the replica needs a snapshot"),
            RoomError::Diff(message) => write!(f, "cannot compare the drawings: {message}"),
        }
    }
}

impl std::error::Error for RoomError {}

/// Why a tick published nothing although the drawing differs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waiting {
    /// Another participant holds the drawing's scope lock.
    Locked,
    /// A table, layout or header change is not carried by this increment.
    Tables,
    /// An entity names a layer the replica does not have yet.
    Layers,
}

/// What one tick did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tick {
    /// The replica moved and the caller should adopt this drawing.
    pub applied: Option<Drawing>,
    /// The tick submitted the local difference.
    pub published: bool,
    /// The drawing differs but the tick could not send it yet.
    pub waiting: Option<Waiting>,
}

/// One participant's half of a live document: a session, a replica and its scope lock.
pub struct LiveRoom<L: LiveLink> {
    client: LiveClient<L>,
    document: DocumentId,
    actor: String,
    session: SessionId,
    /// The contract's role for this participant, as the relay stamped it.
    role: Role,
    /// The scope lock is held by this session (the relay is still the authority).
    locked: bool,
    /// The last ephemeral value published per kind, so a repeated value is not sent again.
    announced: BTreeMap<String, Vec<u8>>,
    /// The relay's latest presence values.
    presence: Vec<PeerPresence>,
}

impl<L: LiveLink> LiveRoom<L> {
    /// Join a fresh session with `drawing` as the replica at `version`.
    ///
    /// `role` is only the request's hint: the relay stamps the real role on the peer. The second
    /// value is the room's drawing when the join carried a tail the caller should adopt.
    pub fn open(
        link: L,
        document: DocumentId,
        actor: impl Into<String>,
        role: Role,
        drawing: Drawing,
        version: u64,
    ) -> Result<(LiveRoom<L>, Option<Drawing>), RoomError> {
        let client = LiveClient::new(link, document.clone(), drawing, version);
        LiveRoom::joined(client, document, actor.into(), role, Join::New)
    }

    /// Reconnect under `session`: the relay keeps the identity, the locks and the tail's place.
    pub fn resume(
        link: L,
        document: DocumentId,
        actor: impl Into<String>,
        role: Role,
        drawing: Drawing,
        version: u64,
        session: SessionId,
    ) -> Result<(LiveRoom<L>, Option<Drawing>), RoomError> {
        let client = LiveClient::resume(link, document.clone(), drawing, version, session.clone());
        LiveRoom::joined(client, document, actor.into(), role, Join::Session(session))
    }

    fn joined(
        client: LiveClient<L>,
        document: DocumentId,
        actor: String,
        role: Role,
        resume: Join,
    ) -> Result<(LiveRoom<L>, Option<Drawing>), RoomError> {
        let request = JoinRequest { display: actor.clone(), role, resume };
        let joined = client.join(&document, &request).map_err(|error| room_error(&client, error))?;
        let adopted = (!joined.tail.is_empty()).then(|| client.drawing());
        let mut room = LiveRoom {
            client,
            document,
            actor,
            session: joined.session,
            role: joined.peer.role,
            locked: !joined.locks.is_empty(),
            announced: BTreeMap::new(),
            presence: Vec::new(),
        };
        // Presence is not the reason a join fails: a relay that refuses it still serves the room.
        if let Ok(peers) = room.client.snapshot(&room.document) {
            room.presence = peers;
        }
        Ok((room, adopted))
    }

    /// The document this room serves.
    pub fn document(&self) -> &DocumentId {
        &self.document
    }

    /// The session the relay minted.
    pub fn session(&self) -> &SessionId {
        &self.session
    }

    /// The role the relay stamped on this participant.
    pub fn role(&self) -> Role {
        self.role
    }

    /// The version the replica shows.
    pub fn version(&self) -> u64 {
        self.client.version()
    }

    /// The drawing the replica shows.
    pub fn drawing(&self) -> Drawing {
        self.client.drawing()
    }

    /// The state a sync indicator shows.
    pub fn status(&self) -> Status {
        self.client.status()
    }

    /// Whether the replica waits for a snapshot instead of a tail.
    pub fn needs_snapshot(&self) -> bool {
        self.client.needs_snapshot()
    }

    /// The relay's latest presence values.
    pub fn presence(&self) -> &[PeerPresence] {
        &self.presence
    }

    /// Replace the replica after the relay's journal no longer reaches it, then resume the
    /// session from the snapshot's version.
    pub fn resync(&mut self, drawing: Drawing, version: u64) -> Result<Option<Drawing>, RoomError> {
        self.client.resync(drawing, version);
        let request = JoinRequest { display: self.actor.clone(), role: self.role, resume: Join::Session(self.session.clone()) };
        let joined = self.client.join(&self.document, &request).map_err(|error| room_error(&self.client, error))?;
        if !joined.tail.is_empty() {
            self.client.catch_up().map_err(|error| room_error(&self.client, error))?;
        }
        Ok((!joined.tail.is_empty()).then(|| self.client.drawing()))
    }

    /// One app beat: catch up, publish presence, then feed the local difference.
    ///
    /// A tick that applied a remote tail returns before feeding, so a stale local copy never
    /// overwrites a peer's write in the same step. Presence is published before the feed, so a
    /// tick refused by the lock still tells the others where this participant is.
    pub fn tick(&mut self, engine: &Drawing) -> Result<Tick, RoomError> {
        let before = self.client.version();
        match self.client.catch_up() {
            Ok(version) => {
                if version != before {
                    self.refresh_presence();
                    return Ok(Tick { applied: Some(self.client.drawing()), published: false, waiting: None });
                }
            }
            Err(error) => return Err(room_error(&self.client, error)),
        }
        self.refresh_presence();
        if self.role == Role::View {
            return Ok(Tick::default());
        }

        let replica = self.client.drawing();
        let mut registry = TableRegistry::new();
        registry.reconcile(&replica);
        let changes = diff_all(&replica, engine, &mut registry, &TableRenames::default()).map_err(|error| RoomError::Diff(error.to_string()))?;
        if changes.is_empty() {
            return Ok(Tick::default());
        }
        if changes.iter().any(waits_for_tables) {
            return Ok(Tick { waiting: Some(Waiting::Tables), ..Tick::default() });
        }
        if changes.iter().filter_map(named_layer).any(|layer| !replica.layers.iter().any(|l| l.name.eq_ignore_ascii_case(&layer))) {
            return Ok(Tick { waiting: Some(Waiting::Layers), ..Tick::default() });
        }
        match self.client.acquire(&self.document, &self.session, &Scope::new(DRAWING_SCOPE), LOCK_TTL_MS) {
            Ok(_) => self.locked = true,
            Err(SessionError::Locked { .. }) => return Ok(Tick { waiting: Some(Waiting::Locked), ..Tick::default() }),
            Err(error) => return Err(room_error(&self.client, error)),
        }
        let payload = serde_json::to_vec(&changes).map_err(|error| RoomError::Diff(error.to_string()))?;
        let body = Body::Command { scope: Scope::new(DRAWING_SCOPE), payload };
        self.client.submit(&self.document, &self.session, body).map_err(|error| room_error(&self.client, error))?;
        self.refresh_presence();
        Ok(Tick { applied: Some(self.client.drawing()), published: true, waiting: None })
    }

    /// Publish this participant's latest value for one kind, when it changed.
    pub fn announce(&mut self, kind: &str, payload: Vec<u8>) -> Result<bool, RoomError> {
        if self.announced.get(kind) == Some(&payload) {
            return Ok(false);
        }
        self.client.publish(&self.document, &self.session, kind, payload.clone()).map_err(presence_error)?;
        self.announced.insert(kind.to_owned(), payload);
        Ok(true)
    }

    /// Drop the session and this participant's presence; the drawing stays where it is.
    pub fn leave(&mut self) -> Result<(), RoomError> {
        Presence::leave(&self.client, &self.document, &self.session).map_err(presence_error)?;
        Session::leave(&self.client, &self.document, &self.session).map_err(|error| room_error(&self.client, error))?;
        self.locked = false;
        Ok(())
    }

    fn refresh_presence(&mut self) {
        if let Ok(peers) = self.client.snapshot(&self.document) {
            self.presence = peers;
        }
    }
}

/// A change this increment does not carry, because it needs more than a replica-to-drawing diff.
fn waits_for_tables(change: &Change) -> bool {
    matches!(
        change,
        Change::TableCreate { .. }
            | Change::TableRename { .. }
            | Change::RecordUpdate { .. }
            | Change::TableDelete { .. }
            | Change::HeaderSet { .. }
            | Change::ActiveLayout { .. }
            | Change::LayoutCreate { .. }
            | Change::LayoutRename { .. }
            | Change::LayoutDelete { .. }
    )
}

/// The layer an entity change names, when it names one.
fn named_layer(change: &Change) -> Option<String> {
    match change {
        Change::EntityCreate { entity, .. } | Change::EntityReplace { entity, .. } => Some(entity.common.layer.clone()),
        Change::BlockCreate { entities, .. } => entities.first().map(|entity| entity.common.layer.clone()),
        _ => None,
    }
}

fn room_error<L: LiveLink>(client: &LiveClient<L>, error: SessionError) -> RoomError {
    if let Some(message) = client.link_error() {
        return RoomError::Link(message);
    }
    match error {
        SessionError::UnknownSession => RoomError::SessionGone,
        _ if client.needs_snapshot() => RoomError::Snapshot,
        other => RoomError::Contract(other),
    }
}

fn presence_error(error: craft_live::PresenceError) -> RoomError {
    match error {
        craft_live::PresenceError::Absent => RoomError::Link("presence is absent".into()),
        craft_live::PresenceError::UnknownSession => RoomError::SessionGone,
    }
}
