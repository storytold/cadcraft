//! The app's beat over the contract: join, feed, pump and presence without a UI.
//!
//! [`LiveRoom`] owns one [`LiveClient`] and what a participant's half of a session needs. A
//! [`LiveRoom::tick`] catches the replica up from the relay's tail, publishes presence and
//! submits the drawing's difference as one ordered change set under a scope lock; the caller
//! adopts the drawing the replica shows.
//!
//! Entity, block, constraint and table changes ride the contract now. A rename is not guessed
//! from the replica: the engine's registry (the engine's record registry) saw it and the
//! caller hands the pairs to [`LiveRoom::tick`], so one change carries the rename and a layer's
//! objects are not cascaded away by a delete the rename never was.
//!
//! A join with history does not lose this window's own edits: [`LiveRoom::open`] applies them to
//! the replica by identity ([`cadcraft_collab::merge_local`]) and hands the merged drawing back
//! to adopt, while the replica stays the history so the first tick publishes the local delta.
//!
//! Text is the contract's lock-free surface: [`LiveRoom::read_text`] reads the string the relay's
//! engine resolved, [`LiveRoom::append_text`]/[`LiveRoom::replace_text`] author this room's own
//! run, and [`LiveRoom::adopt_text`] mirrors it into the replica's addressed field. A text is the
//! contents of one mtext or the value of one attribute, named by the entity's handle; geometry,
//! style and placement stay on the ordered change set.
//!
//! Reconnect is the contract's resume: a new room under the relay's session applies the tail
//! after the replica's version. A replica the journal no longer serves asks for a snapshot:
//! [`LiveRoom::resync`] replaces it and joins again. Nothing here names a socket or a frame.
//!
//! Undo is per participant. Each publish records this window's own change set and its inverse
//! ([`LiveHistory`]); [`LiveRoom::undo`] replays the inverse on the shared drawing, so a peer's
//! change made after the step stays. The engine's snapshot history is dropped on adopt, which is
//! why these steps travel as changes instead: they survive a peer's update, a reconnect
//! ([`LiveRoom::resume`] takes the history) and a snapshot.

use std::collections::BTreeMap;

use cadcraft_collab::{Change, TableRegistry, TableRenames, diff_all, merge_local};
use cadcraft_doc::{Drawing, Handle};
use craft_live::{
    Body, DocumentId, Join, JoinRequest, PeerPresence, Presence, Role, Scope, Session, SessionError, SessionId, TextError, TextId, TextOp, Texts,
};

use crate::driver::Status;
use crate::history::LiveHistory;
use crate::live::{LiveClient, LiveLink, changes_in_tail};
use crate::presence::{Place, Selection, place_payload, selection_payload};
use crate::text::{TextAddress, TextDraft};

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
    /// The host wrote the call and has not received the relay's answer yet. Not a failure: retry
    /// the same beat, and the room keeps every call it already sent.
    Pending,
    /// The relay refused the call; the status word says which.
    Contract(SessionError),
    /// The relay no longer knows the session; the caller joins fresh and takes a snapshot.
    SessionGone,
    /// The replica cannot be served from the journal; the caller takes a snapshot and resyncs.
    Snapshot,
    /// The two drawings could not be compared.
    Diff(String),
    /// This window's own changes did not fit the history the join brought.
    Merge(String),
    /// The lock-free text surface refused the call (an uncreated text, a wrong document).
    Text(TextError),
    /// The app's presence payload did not encode.
    Presence(String),
}

impl std::fmt::Display for RoomError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RoomError::Link(message) => write!(f, "the live link: {message}"),
            RoomError::Pending => f.write_str("the relay's answer has not arrived yet"),
            RoomError::Contract(error) => write!(f, "the relay refused the call: {error}"),
            RoomError::SessionGone => f.write_str("the relay no longer knows this session"),
            RoomError::Snapshot => f.write_str("the replica needs a snapshot"),
            RoomError::Diff(message) => write!(f, "cannot compare the drawings: {message}"),
            RoomError::Merge(message) => write!(f, "cannot keep this window's changes: {message}"),
            RoomError::Text(error) => write!(f, "the text surface refused the call: {error}"),
            RoomError::Presence(message) => write!(f, "cannot encode presence: {message}"),
        }
    }
}

impl std::error::Error for RoomError {}

/// Why a tick published nothing although the drawing differs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waiting {
    /// Another participant holds the drawing's scope lock.
    Locked,
}

/// What a window brings to a fresh room: the file it was opened from, the changes it made since,
/// and the table renames behind them. The join applies the relay's history to the file and merges
/// these changes by identity, so a join does not lose the window's own edits.
pub struct Window {
    /// The drawing as the file holds it: the common ancestor the relay's history shares.
    pub base: Drawing,
    /// The delta from `base` to what the window shows ([`cadcraft_collab::diff_all`]).
    pub local: Vec<Change>,
    /// The renames the engine's registry saw behind those changes.
    pub renames: TableRenames,
}

/// What a reconnect brings over from the room that lost its link: the replica it showed, the
/// version, the relay's session and this participant's own undo/redo.
pub struct Resume {
    /// The replica the old room showed.
    pub drawing: Drawing,
    /// The version that replica was at.
    pub version: u64,
    /// The session the relay minted; a resume keeps the identity, the locks and the tail's place.
    pub session: SessionId,
    /// This participant's own steps ([`LiveRoom::history`]), so a step survives the reconnect.
    pub history: LiveHistory,
    /// This participant's text drafts ([`LiveRoom::drafts`]), so a character written after the
    /// reconnect keeps a fresh [`ElementId`](craft_live::ElementId) instead of reusing its run's
    /// old ids under the same replica.
    pub drafts: BTreeMap<TextId, TextDraft>,
}

/// What a join carries into the new room: the window's local delta, the renames behind it,
/// this participant's own undo/redo and its text drafts.
struct Carry {
    local: Vec<Change>,
    renames: TableRenames,
    history: LiveHistory,
    drafts: BTreeMap<TextId, TextDraft>,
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
    /// Renames the engine knows but the relay has not carried yet: a tick that waited keeps them
    /// for the first one that submits.
    pending_renames: TableRenames,
    /// The session's record identities, from the join's history and every applied change set: a
    /// delete names the record it removes, not the slot the table happened to hold (ADR 0002).
    registry: TableRegistry,
    /// The character runs this room has written, by text id. The relay's engine is the merge
    /// authority; the draft only names the ids a later delete tombstones.
    drafts: BTreeMap<TextId, TextDraft>,
    /// This participant's own steps over the live drawing: what it published, and the changes
    /// that take each back. A peer's change replaces the drawing but not these steps, and a
    /// reconnect carries them to the resumed room, so undo works after either.
    history: LiveHistory,
}

impl<L: LiveLink> LiveRoom<L> {
    /// Join a fresh session from `base` at `version`, then put this window's own changes on top.
    ///
    /// `role` is only the request's hint: the relay stamps the real role on the peer. The second
    /// value is the drawing the window should adopt: the relay's history with the window's
    /// changes merged by identity, or `None` when there is nothing new.
    pub fn open(
        link: L,
        document: DocumentId,
        actor: impl Into<String>,
        role: Role,
        window: Window,
        version: u64,
    ) -> Result<(LiveRoom<L>, Option<Drawing>), RoomError> {
        let client = LiveClient::new(link, document.clone(), window.base, version);
        let actor = actor.into();
        let history = LiveHistory::new(actor.clone());
        let carry = Carry { local: window.local, renames: window.renames, history, drafts: BTreeMap::new() };
        LiveRoom::joined(client, document, actor, role, Join::New, carry)
    }

    /// Reconnect under the session and with what the old room carried ([`Resume`]): the relay
    /// keeps the identity, the locks and the tail's place, and this participant's own steps come
    /// with the history (`LiveRoom::history`), so a step can still be taken back after a
    /// reconnect.
    pub fn resume(
        link: L,
        document: DocumentId,
        actor: impl Into<String>,
        role: Role,
        resume: Resume,
    ) -> Result<(LiveRoom<L>, Option<Drawing>), RoomError> {
        let client = LiveClient::resume(link, document.clone(), resume.drawing, resume.version, resume.session.clone());
        let carry = Carry { local: Vec::new(), renames: TableRenames::default(), history: resume.history, drafts: resume.drafts };
        LiveRoom::joined(client, document, actor.into(), role, Join::Session(resume.session), carry)
    }

    fn joined(
        client: LiveClient<L>,
        document: DocumentId,
        actor: String,
        role: Role,
        resume: Join,
        carry: Carry,
    ) -> Result<(LiveRoom<L>, Option<Drawing>), RoomError> {
        let Carry { local, renames, history, drafts } = carry;
        let request = JoinRequest { display: actor.clone(), role, resume };
        let joined = client.join(&document, &request).map_err(|error| room_error(&client, error))?;
        // The tail's tables are the identity map a local change is reconciled against: a
        // layer the relay renamed or deleted decides where the window's own objects go.
        let tail_changes = changes_in_tail(&joined.tail).map_err(|error| RoomError::Merge(error.to_string()))?;
        let mut merged = client.drawing();
        if !local.is_empty() {
            merge_local(&mut merged, &tail_changes, &local).map_err(|error| RoomError::Merge(error.to_string()))?;
        }
        let adopted = (!joined.tail.is_empty() || !local.is_empty()).then_some(merged);
        // The identifiers are the session's own: the tail's changes name them, and the
        // replica's drawing gives one to every record the relay held before the tail began.
        let mut registry = TableRegistry::new();
        registry.follow(&tail_changes);
        registry.reconcile(&client.drawing());
        let mut room = LiveRoom {
            client,
            document,
            actor,
            session: joined.session,
            role: joined.peer.role,
            locked: !joined.locks.is_empty(),
            announced: BTreeMap::new(),
            presence: Vec::new(),
            pending_renames: renames,
            registry,
            drafts,
            history,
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

    /// What the replica holds that CADCraft does not model: raw records of unknown types
    /// (proxies among them), records the reader could not place and what it left coarse.
    ///
    /// A join and a snapshot carry the authoritative drawing, so the same list the room holds
    /// reaches this window ([`cadcraft_doc::Unsupported`]); the window warns and goes on editing,
    /// because the objects are drawn and round-trip even though they cannot be edited.
    pub fn unsupported(&self) -> cadcraft_doc::Unsupported {
        self.client.drawing().unsupported()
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
        self.pending_renames = TableRenames::default();
        // A snapshot is a fresh start: every record it holds gets the identity the session uses
        // from here on, and the names it lacks stay unknown until a change creates them.
        self.registry = TableRegistry::new();
        self.registry.reconcile(&self.client.drawing());
        Ok((!joined.tail.is_empty()).then(|| self.client.drawing()))
    }

    /// One app beat: catch up, publish presence, then feed the local difference.
    ///
    /// `renames` are the table renames the engine made since the last tick: a rename is one
    /// change, so a layer keeps its objects on every replica. A tick that applied a remote tail
    /// returns before feeding, so a stale local copy never overwrites a peer's write in the same
    /// step. Presence is published before the feed, so a tick refused by the lock still tells the
    /// others where this participant is.
    pub fn tick(&mut self, engine: &Drawing, renames: &TableRenames) -> Result<Tick, RoomError> {
        let before = self.client.version();
        match self.client.catch_up() {
            Ok(version) => {
                if version != before {
                    self.pending_renames = TableRenames::default();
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

        self.pending_renames.absorb(renames);
        let replica = self.client.drawing();
        // Follow the replica before diffing: a record the relay renamed is known by its new
        // name, and a name it deleted stays a tombstone instead of lending its identity to a
        // record this window creates under the same name later.
        self.registry.prune(&replica);
        self.registry.reconcile(&replica);
        let changes = diff_all(&replica, engine, &mut self.registry, &self.pending_renames).map_err(|error| RoomError::Diff(error.to_string()))?;
        if changes.is_empty() {
            self.pending_renames = TableRenames::default();
            return Ok(Tick::default());
        }
        match self.client.acquire(&self.document, &self.session, &Scope::new(DRAWING_SCOPE), LOCK_TTL_MS) {
            Ok(_) => self.locked = true,
            Err(SessionError::Locked { .. }) => return Ok(Tick { waiting: Some(Waiting::Locked), ..Tick::default() }),
            Err(error) => return Err(room_error(&self.client, error)),
        }
        let payload = serde_json::to_vec(&changes).map_err(|error| RoomError::Diff(error.to_string()))?;
        let body = Body::Command { scope: Scope::new(DRAWING_SCOPE), payload };
        self.client.submit(&self.document, &self.session, body).map_err(|error| room_error(&self.client, error))?;
        // The relay accepted the step: it is this participant's own, so it is the one undo takes
        // back. The inverse is computed from the two drawings, not guessed from the changes.
        let renames_sent = std::mem::take(&mut self.pending_renames);
        self.history.record(&replica, engine, changes, &renames_sent);
        self.refresh_presence();
        Ok(Tick { applied: Some(self.client.drawing()), published: true, waiting: None })
    }

    /// Take this participant's own newest change back on `drawing` and return the drawing the
    /// window should adopt. A peer's change made after it stays: the step travels as the change
    /// set that undoes it, not as a drawing to put back.
    ///
    /// The caller adopts the result, and the next tick publishes the difference as this
    /// participant's write. `None` means every step has been taken back, or no step fits the
    /// shared drawing any more (a peer deleted or replaced what it named).
    pub fn undo(&mut self, drawing: &Drawing) -> Result<Option<Drawing>, RoomError> {
        Ok(self.history.undo(drawing))
    }

    /// Bring this participant's own newest undone change again, on `drawing`.
    pub fn redo(&mut self, drawing: &Drawing) -> Result<Option<Drawing>, RoomError> {
        Ok(self.history.redo(drawing))
    }

    /// How many of this participant's steps can be taken back.
    pub fn undo_len(&self) -> usize {
        self.history.undo_len()
    }

    /// How many of this participant's steps can be brought again.
    pub fn redo_len(&self) -> usize {
        self.history.redo_len()
    }

    /// This participant's own undo/redo, for a room that reconnects under a new link. Another
    /// participant's steps are never here: a room records only what this window published.
    pub fn history(&self) -> &LiveHistory {
        &self.history
    }

    /// This participant's own text drafts, for a room that reconnects under a new link: a resumed
    /// room continues each draft's element counter instead of reusing ids under the same replica.
    pub fn drafts(&self) -> &BTreeMap<TextId, TextDraft> {
        &self.drafts
    }

    /// Read a text through the relay's `Texts` surface. `None` means the room has no text at that
    /// address yet, not that the entity is empty.
    pub fn read_text(&self, address: &TextAddress) -> Result<Option<String>, RoomError> {
        match Texts::text(&self.client, &self.document, &address.text_id()) {
            Ok(text) => Ok(Some(text)),
            Err(TextError::Unknown) => Ok(None),
            Err(error) => Err(RoomError::Text(error)),
        }
    }

    /// Pull the resolved text at `address` into the replica's drawing and report what the window
    /// should adopt. `None` means the relay has no text there.
    pub fn adopt_text(&mut self, address: &TextAddress) -> Result<Option<Drawing>, RoomError> {
        let Some(resolved) = self.read_text(address)? else { return Ok(None) };
        self.client.mirror_text(address, &resolved).map_err(RoomError::Text)?;
        Ok(Some(self.client.drawing()))
    }

    /// Append `text` to this room's own run at `address`, then mirror the resolved string.
    ///
    /// A viewer is refused before anything reaches the relay; the relay's transport checks the
    /// same rule against the admitted session. The run is this room's: a character a peer inserted
    /// is not named by a later [`LiveRoom::replace_text`], so the engine keeps it.
    pub fn append_text(&mut self, address: &TextAddress, text: &str) -> Result<Option<Drawing>, RoomError> {
        self.author_text(address, |draft| draft.append(text))
    }

    /// Tombstone this room's own run at `address` and write `text` in its place.
    pub fn replace_text(&mut self, address: &TextAddress, text: &str) -> Result<Option<Drawing>, RoomError> {
        self.author_text(address, |draft| draft.replace(text))
    }

    fn author_text(&mut self, address: &TextAddress, write: impl FnOnce(&mut TextDraft) -> Vec<TextOp>) -> Result<Option<Drawing>, RoomError> {
        if self.role == Role::View {
            return Err(RoomError::Contract(SessionError::ReadOnly));
        }
        let replica = self.client.replica().ok_or(RoomError::Contract(SessionError::Absent))?;
        let id = address.text_id();
        let ops = write(self.drafts.entry(id.clone()).or_insert_with(|| TextDraft::new(id.clone(), replica)));
        Texts::create(&self.client, &self.document, &id).map_err(RoomError::Text)?;
        for op in &ops {
            Texts::apply(&self.client, &self.document, &id, op).map_err(RoomError::Text)?;
        }
        let resolved = Texts::text(&self.client, &self.document, &id).map_err(RoomError::Text)?;
        self.client.mirror_text(address, &resolved).map_err(RoomError::Text)?;
        Ok(Some(self.client.drawing()))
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

    /// Publish this window's place: the tab and layer it shows and its pointer, in world
    /// coordinates when the pointer is over the drawing. A repeated place is not sent again.
    ///
    /// Presence is the contract's ephemeral state: it moves no version and takes no lock, and a
    /// viewer publishes it like an editor while still being refused every drawing change.
    pub fn announce_place(&mut self, space: &str, layer: &str, cursor: Option<[f64; 2]>) -> Result<bool, RoomError> {
        let place = Place { space: space.to_owned(), layer: layer.to_owned(), cursor };
        let payload = place_payload(&place).map_err(|error| RoomError::Presence(error.to_string()))?;
        self.announce(craft_live::CURSOR, payload)
    }

    /// Publish the objects this window has selected, by handle, under the contract's `selection`
    /// kind. The tab rides along, so a peer in another layout does not highlight the wrong sheet.
    pub fn announce_selection(&mut self, space: &str, handles: &[Handle]) -> Result<bool, RoomError> {
        let selection = Selection { space: space.to_owned(), handles: handles.iter().map(|handle| handle.0).collect() };
        let payload = selection_payload(&selection).map_err(|error| RoomError::Presence(error.to_string()))?;
        self.announce(craft_live::SELECTION, payload)
    }

    /// Drop the session and this participant's presence; the drawing stays where it is.
    ///
    /// The relay forgets the session's place and selection with it, so peers stop drawing this
    /// window's cursor the moment it leaves.
    pub fn leave(&mut self) -> Result<(), RoomError> {
        Presence::leave(&self.client, &self.document, &self.session).map_err(presence_error)?;
        Session::leave(&self.client, &self.document, &self.session).map_err(|error| room_error(&self.client, error))?;
        self.locked = false;
        self.presence.clear();
        self.announced.clear();
        Ok(())
    }

    fn refresh_presence(&mut self) {
        if let Ok(peers) = self.client.snapshot(&self.document) {
            self.presence = peers;
        }
    }
}

fn room_error<L: LiveLink>(client: &LiveClient<L>, error: SessionError) -> RoomError {
    if client.link_pending() {
        return RoomError::Pending;
    }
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
