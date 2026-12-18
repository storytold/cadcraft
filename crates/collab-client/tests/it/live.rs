//! The client half of the RFC-0020 contract, over `craft_live`'s own `MockHub`.
//!
//! `MockHub` owns the sequencing, the scope locks, the session identities and the tail; the shim
//! below adds the two things a CADCraft relay adds on top of it: a command payload is executed
//! into a change set (`Body::Frame`) before it is journaled, and a resume hands out only the tail
//! this session has not received yet (the mock stores no per-session acknowledgement). The rest is
//! the contract as written: two clients, one sequence, a replica each that catches up through the
//! envelope alone.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use cadcraft_collab::diff;
use cadcraft_collab_client::{
    LiveAnswer, LiveBody, LiveCall, LiveClient, LiveEntry, LiveError, LiveJoin, LiveLink, LiveLinkError, LiveLock, LivePeer, LivePresence, LiveRole,
    Status, TextDraft, mtext_text_id,
};
use cadcraft_doc::geom::Vec3;
use cadcraft_doc::{Common, Drawing, Entity, EntityKind, Handle, MText, Point, Space};
use craft_live::{
    Body, DocumentId, Join, JoinRequest, MockHub, Presence, ReplicaId, Role, Scope, Sequence, Session, SessionError, SessionId, TextError, TextId,
    Texts,
};

fn doc() -> DocumentId {
    DocumentId::new("plan.dxf")
}

fn point(x: f64) -> EntityKind {
    EntityKind::Point(Point { p: Vec3::new(x, 0.0, 0.0), angle: 0.0 })
}

fn with_point(x: f64) -> Drawing {
    let mut drawing = Drawing::new_metric();
    drawing.add(&Space::Model, Common::default(), point(x)).expect("a point");
    drawing
}

fn changes(before: &Drawing, after: &Drawing) -> Vec<cadcraft_collab::Change> {
    diff(before, after, &Space::Model).expect("a diff")
}

fn command(scope: &str, payload: &[u8]) -> Body {
    Body::Command { scope: Scope::new(scope), payload: payload.to_vec() }
}

fn framed(changes: &[cadcraft_collab::Change]) -> Vec<u8> {
    serde_json::to_vec(changes).expect("a change set encodes")
}

/// `MockHub` plus the relay's execution and resume-acknowledgement behaviour.
#[derive(Clone)]
pub(crate) struct MockRelay {
    hub: Arc<MockHub>,
    /// How far each session's tail was handed out. A resume starts after it, so a client sees
    /// its own submissions and the peers' once, in order.
    handed: Arc<Mutex<HashMap<String, u64>>>,
    /// The link is down: every call fails as a dropped socket does.
    down: Arc<std::sync::atomic::AtomicBool>,
}

impl MockRelay {
    pub(crate) fn new() -> Self {
        MockRelay {
            hub: Arc::new(MockHub::new()),
            handed: Arc::new(Mutex::new(HashMap::new())),
            down: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    /// Take the link down, or bring it back.
    pub(crate) fn set_down(&self, down: bool) {
        self.down.store(down, std::sync::atomic::Ordering::SeqCst);
    }

    /// Move the relay's clock forward, so a scope lock taken earlier expires and the next
    /// participant can take the drawing.
    pub(crate) fn advance_ms(&self, ms: u64) {
        self.hub.advance_ms(ms);
    }

    fn handed(&self, session: &SessionId) -> u64 {
        self.handed.lock().expect("the ack map").get(session.as_str()).copied().unwrap_or(0)
    }

    fn remember(&self, session: &SessionId, sequence: u64) {
        self.handed.lock().expect("the ack map").insert(session.as_str().to_owned(), sequence);
    }

    fn join(&self, document: &DocumentId, display: &str, role: Role, resume: Join) -> Result<craft_live::Joined, SessionError> {
        self.hub.join(document, &JoinRequest { display: display.to_owned(), role, resume })
    }

    /// The relay's answer to one envelope call.
    fn handle(&self, call: LiveCall) -> Result<LiveAnswer, LiveLinkError> {
        match call {
            LiveCall::Join { document, display, role, resume } => self.handle_join(&DocumentId::new(document), &display, role.into(), resume),
            LiveCall::Acquire { document, session, scope, ttl_ms } => {
                let lock = self.hub.acquire(&DocumentId::new(document), &SessionId::new(session), &Scope::new(scope), ttl_ms);
                Ok(match lock {
                    Ok(lock) => lock_answer(lock),
                    Err(error) => LiveAnswer::Refused { error: error.into() },
                })
            }
            LiveCall::Refresh { document, session, scope, ttl_ms } => {
                let lock = self.hub.refresh(&DocumentId::new(document), &SessionId::new(session), &Scope::new(scope), ttl_ms);
                Ok(match lock {
                    Ok(lock) => lock_answer(lock),
                    Err(error) => LiveAnswer::Refused { error: error.into() },
                })
            }
            LiveCall::Release { document, session, scope } => {
                let released = self.hub.release(&DocumentId::new(document), &SessionId::new(session), &Scope::new(scope));
                Ok(match released {
                    Ok(()) => LiveAnswer::Done,
                    Err(error) => LiveAnswer::Refused { error: error.into() },
                })
            }
            LiveCall::Submit { document, session, body } => Ok(self.submit(&DocumentId::new(document), &SessionId::new(session), body.into())),
            LiveCall::Leave { document, session } => {
                let left = Session::leave(&*self.hub, &DocumentId::new(document), &SessionId::new(session));
                Ok(match left {
                    Ok(()) => LiveAnswer::Done,
                    Err(error) => LiveAnswer::Refused { error: error.into() },
                })
            }
            LiveCall::Publish { document, session, kind, payload } => {
                let published = self.hub.publish(&DocumentId::new(document), &SessionId::new(session), &kind, payload);
                Ok(match published {
                    Ok(()) => LiveAnswer::Done,
                    Err(error) => LiveAnswer::Refused { error: presence_live_error(error) },
                })
            }
            LiveCall::Presence { document } => match self.hub.snapshot(&DocumentId::new(document)) {
                Ok(peers) => Ok(LiveAnswer::Presence { peers: peers.into_iter().map(LivePresence::from).collect() }),
                Err(error) => Ok(LiveAnswer::Refused { error: presence_live_error(error) }),
            },
            LiveCall::LeavePresence { document, session } => {
                let left = Presence::leave(&*self.hub, &DocumentId::new(document), &SessionId::new(session));
                Ok(match left {
                    Ok(()) => LiveAnswer::Done,
                    Err(error) => LiveAnswer::Refused { error: presence_live_error(error) },
                })
            }
            // The hub owns the text engine; the role check lives in the room (a text has no scope
            // lock to test the session's role against here).
            LiveCall::CreateText { document, text, .. } => {
                let created = self.hub.create(&DocumentId::new(document), &TextId::new(text));
                Ok(match created {
                    Ok(_) => LiveAnswer::Done,
                    Err(error) => LiveAnswer::Refused { error: text_live_error(error) },
                })
            }
            LiveCall::ApplyText { document, text, operation, .. } => {
                let operation = match operation.to_op() {
                    Ok(operation) => operation,
                    Err(message) => return Ok(LiveAnswer::Refused { error: LiveError::Invalid { message } }),
                };
                let document = DocumentId::new(document);
                let text = TextId::new(text);
                Ok(match self.hub.apply(&document, &text, &operation).and_then(|_| self.hub.text(&document, &text)) {
                    Ok(resolved) => LiveAnswer::Text { text: resolved },
                    Err(error) => LiveAnswer::Refused { error: text_live_error(error) },
                })
            }
            LiveCall::ReadText { document, text, .. } => Ok(match self.hub.text(&DocumentId::new(document), &TextId::new(text)) {
                Ok(resolved) => LiveAnswer::Text { text: resolved },
                Err(error) => LiveAnswer::Refused { error: text_live_error(error) },
            }),
        }
    }

    fn handle_join(&self, document: &DocumentId, display: &str, role: Role, resume: LiveJoin) -> Result<LiveAnswer, LiveLinkError> {
        match resume {
            LiveJoin::Session { session } => self.resume_join(document, display, role, session),
            LiveJoin::After { sequence } => self.fresh_join(document, display, role, Join::After(Sequence(sequence))),
            LiveJoin::New => self.fresh_join(document, display, role, Join::New),
        }
    }

    fn fresh_join(&self, document: &DocumentId, display: &str, role: Role, resume: Join) -> Result<LiveAnswer, LiveLinkError> {
        let joined = match self.join(document, display, role, resume) {
            Ok(joined) => joined,
            Err(error) => return Ok(LiveAnswer::Refused { error: error.into() }),
        };
        self.remember(&joined.session, joined.sequence.0);
        let tail = joined.tail.iter().map(LiveEntry::from).collect();
        Ok(joined_answer(joined, tail))
    }

    /// The mock keeps no per-session acknowledgement: resume the identity and the locks from
    /// `MockHub`, then hand out the tail with a second join from the sequence this shim has
    /// already given this session.
    fn resume_join(&self, document: &DocumentId, display: &str, role: Role, session: String) -> Result<LiveAnswer, LiveLinkError> {
        let id = SessionId::new(session);
        let handed = self.handed(&id);
        let identity = match self.join(document, display, role, Join::Session(id)) {
            Ok(joined) => joined,
            Err(error) => return Ok(LiveAnswer::Refused { error: error.into() }),
        };
        let tail = match self.join(document, display, role, Join::After(Sequence(handed))) {
            Ok(joined) => joined.tail,
            Err(error) => return Ok(LiveAnswer::Refused { error: error.into() }),
        };
        self.remember(&identity.session, identity.sequence.0);
        Ok(joined_answer(identity, tail.iter().map(LiveEntry::from).collect()))
    }

    /// The relay's executor: a command payload becomes the change set journaled as a frame.
    fn submit(&self, document: &DocumentId, session: &SessionId, body: Body) -> LiveAnswer {
        let (scope, payload) = match body {
            Body::Command { scope, payload } => (scope, payload),
            Body::Crdt { .. } => {
                return LiveAnswer::Refused {
                    error: LiveError::Invalid { message: "this relay sequences structured commands only: the lock-free text path is absent".into() },
                };
            }
            Body::Frame(_) => {
                return LiveAnswer::Refused {
                    error: LiveError::Invalid { message: "this relay returns change sets in frames; it does not accept them from a client".into() },
                };
            }
        };
        // The contract requires the scope lock before the executor runs; `refresh` succeeds only
        // for the holder, so it is the check without a second lock table.
        if let Err(error) = self.hub.refresh(document, session, &scope, 60_000) {
            return LiveAnswer::Refused { error: error.into() };
        }
        match self.hub.submit(document, session, Body::Frame(craft_live::Frame::new(payload))) {
            Ok(sequence) => LiveAnswer::Sequence { sequence: sequence.0 },
            Err(error) => LiveAnswer::Refused { error: error.into() },
        }
    }
}

impl LiveLink for MockRelay {
    fn call(&mut self, call: LiveCall) -> Result<LiveAnswer, LiveLinkError> {
        if self.down.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(LiveLinkError("the link is down".into()));
        }
        self.handle(call)
    }
}

/// A host whose answers arrive on a later event, as a browser's socket does: the next `hold` calls
/// are written but report [`LiveLinkError::pending`] without reaching the relay. Retrying the same
/// room call is what the app does on its next beat.
#[derive(Clone)]
pub(crate) struct Deferred {
    inner: MockRelay,
    hold: Arc<std::sync::atomic::AtomicUsize>,
}

impl Deferred {
    pub(crate) fn new(inner: MockRelay, hold: usize) -> Self {
        Deferred { inner, hold: Arc::new(std::sync::atomic::AtomicUsize::new(hold)) }
    }

    /// Hold back the next `calls` calls, as a browser link whose answers have not arrived.
    pub(crate) fn hold(&self, calls: usize) {
        self.hold.store(calls, std::sync::atomic::Ordering::SeqCst);
    }
}

impl LiveLink for Deferred {
    fn call(&mut self, call: LiveCall) -> Result<LiveAnswer, LiveLinkError> {
        if self.hold.load(std::sync::atomic::Ordering::SeqCst) > 0 {
            self.hold.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            return Err(LiveLinkError::pending());
        }
        self.inner.call(call)
    }
}

fn text_live_error(error: TextError) -> LiveError {
    match error {
        TextError::Absent => LiveError::Absent,
        TextError::Unknown => LiveError::Invalid { message: "unknown text".into() },
        TextError::Invalid => LiveError::Invalid { message: "the engine rejected the operation".into() },
    }
}

fn presence_live_error(error: craft_live::PresenceError) -> LiveError {
    match error {
        craft_live::PresenceError::Absent => LiveError::Absent,
        craft_live::PresenceError::UnknownSession => LiveError::UnknownSession,
    }
}

fn lock_answer(lock: craft_live::Lock) -> LiveAnswer {
    let lock = LiveLock::from(lock);
    LiveAnswer::Lock { scope: lock.scope, session: lock.session, expires_in_ms: lock.expires_in_ms }
}

fn joined_answer(joined: craft_live::Joined, tail: Vec<LiveEntry>) -> LiveAnswer {
    LiveAnswer::Joined {
        session: joined.session.as_str().to_owned(),
        peer: LivePeer::from(joined.peer),
        relay: joined.relay.as_str().to_owned(),
        sequence: joined.sequence.0,
        replica: joined.replica.0,
        resumed: joined.resumed,
        tail,
        locks: joined.locks.into_iter().map(LiveLock::from).collect(),
    }
}

fn join(client: &LiveClient<MockRelay>, display: &str, role: LiveRole) -> craft_live::Joined {
    client.join(&doc(), &JoinRequest { display: display.to_owned(), role: role.into(), resume: Join::New }).expect("a fresh session joins")
}

/// Two clients over one relay converge: each sees the other's command through the tail, and each
/// command is sequenced once.
#[test]
fn two_clients_converge_through_the_contract() {
    let relay = MockRelay::new();
    let before = Drawing::new_metric();
    let after_one = with_point(1.0);
    let after_two = {
        let mut drawing = after_one.clone();
        drawing.add(&Space::Model, Common::default(), point(2.0)).expect("a second point");
        drawing
    };

    let ann = LiveClient::new(relay.clone(), doc(), before.clone(), 0);
    let bob = LiveClient::new(relay.clone(), doc(), before.clone(), 0);
    assert!(!join(&ann, "ann", LiveRole::Edit).resumed);
    join(&bob, "bob", LiveRole::Edit);

    let ann_session = ann.session().expect("ann joined");
    ann.acquire(&doc(), &ann_session, &Scope::new("model"), 60_000).expect("the scope is free");
    let first = command("model", &framed(&changes(&before, &after_one)));
    assert_eq!(ann.submit(&doc(), &ann_session, first).expect("the command runs"), Sequence(1));
    assert_eq!(ann.version(), 1);
    assert_eq!(ann.drawing().space(&Space::Model), after_one.space(&Space::Model), "the client applied the relay's change set");
    ann.release(&doc(), &ann_session, &Scope::new("model")).expect("the scope is released");

    assert_eq!(bob.catch_up().expect("the peer catches up"), 1);
    assert_eq!(bob.drawing().space(&Space::Model), after_one.space(&Space::Model), "the peer converged through the tail alone");

    let bob_session = bob.session().expect("bob joined");
    bob.acquire(&doc(), &bob_session, &Scope::new("model"), 60_000).expect("the scope is free again");
    let second = command("model", &framed(&changes(&after_one, &after_two)));
    assert_eq!(bob.submit(&doc(), &bob_session, second).expect("the second command runs"), Sequence(2));
    assert_eq!(ann.catch_up().expect("ann catches up"), 2);
    assert_eq!(ann.drawing().space(&Space::Model), after_two.space(&Space::Model));

    assert_eq!(ann.status(), Status::InSync);
    assert_eq!(bob.status(), Status::InSync);
    assert!(!ann.needs_snapshot());
    assert!(!bob.needs_snapshot());
}

/// A viewer may hold a scope but not write, and the two bodies the app relay refuses are refused
/// here as well instead of being pretended into the journal.
#[test]
fn a_viewer_cannot_write_and_a_refused_body_moves_no_version() {
    let relay = MockRelay::new();
    let viewer = LiveClient::new(relay, doc(), Drawing::new_metric(), 0);
    join(&viewer, "v", LiveRole::View);
    let session = viewer.session().expect("the viewer joined");
    viewer.acquire(&doc(), &session, &Scope::new("model"), 60_000).expect("a viewer may hold a scope");

    assert_eq!(viewer.submit(&doc(), &session, command("model", b"[]")), Err(SessionError::ReadOnly));
    assert!(matches!(viewer.submit(&doc(), &session, Body::Crdt { kind: "text".into(), payload: vec![1] }), Err(SessionError::Invalid(_))));
    assert!(matches!(viewer.submit(&doc(), &session, Body::Frame(craft_live::Frame::new(vec![1]))), Err(SessionError::Invalid(_))));
    assert_eq!(viewer.version(), 0, "a refused body moves nothing");
    assert!(!viewer.needs_snapshot(), "a refusal is not a broken replica");
}

/// A replica that is behind what the relay already handed out is a gap: it asks for a snapshot
/// instead of reporting a caught-up replica, and the snapshot then rejoins.
#[test]
fn a_replica_behind_the_handed_tail_asks_for_a_snapshot() {
    let relay = MockRelay::new();
    let before = Drawing::new_metric();
    let after_one = with_point(1.0);

    let ann = LiveClient::new(relay.clone(), doc(), before.clone(), 0);
    join(&ann, "ann", LiveRole::Edit);
    let session = ann.session().expect("ann joined");
    ann.acquire(&doc(), &session, &Scope::new("model"), 60_000).expect("the scope is free");
    ann.submit(&doc(), &session, command("model", &framed(&changes(&before, &after_one)))).expect("the command runs");
    assert_eq!(ann.version(), 1);

    // The same session resumes with a snapshot from before the version the relay handed out.
    let stale = LiveClient::resume(relay, doc(), before, 0, session.clone());
    let refused = stale.join(&doc(), &JoinRequest { display: "ann".to_owned(), role: Role::Edit, resume: Join::Session(session.clone()) });
    assert!(refused.is_err(), "a replica at version 0 cannot resume a session already at version 1");
    assert!(stale.needs_snapshot());
    assert_eq!(stale.version(), 0);

    stale.resync(after_one.clone(), 1);
    assert!(!stale.needs_snapshot());
    let rejoined = stale
        .join(&doc(), &JoinRequest { display: "ann".to_owned(), role: Role::Edit, resume: Join::Session(session) })
        .expect("the snapshot rejoins the session");
    assert!(rejoined.resumed);
    assert_eq!(stale.version(), 1);
    assert_eq!(stale.status(), Status::InSync);
}

/// A reconnect keeps the session, the replica identity and the locks, and the resumed session can
/// write under the lock it never dropped.
#[test]
fn a_resume_keeps_identity_and_locks() {
    let relay = MockRelay::new();
    let before = Drawing::new_metric();
    let after_one = with_point(1.0);
    let after_two = {
        let mut drawing = after_one.clone();
        drawing.add(&Space::Model, Common::default(), point(2.0)).expect("a second point");
        drawing
    };

    let ann = LiveClient::new(relay.clone(), doc(), before.clone(), 0);
    join(&ann, "ann", LiveRole::Edit);
    let session = ann.session().expect("ann joined");
    ann.acquire(&doc(), &session, &Scope::new("model"), 60_000).expect("the scope is free");
    ann.submit(&doc(), &session, command("model", &framed(&changes(&before, &after_one)))).expect("the command runs");
    let replica = ann.replica().expect("the relay granted a replica");

    let reconnected = LiveClient::resume(relay.clone(), doc(), ann.drawing(), 1, session.clone());
    let joined = reconnected
        .join(&doc(), &JoinRequest { display: "ann".to_owned(), role: Role::Edit, resume: Join::Session(session.clone()) })
        .expect("the session resumes");
    assert!(joined.resumed);
    assert_eq!(joined.session, session);
    assert_eq!(joined.replica, replica, "the replica identity is granted, not re-minted");
    assert_eq!(joined.locks.len(), 1, "the lock survives the reconnect");
    assert_eq!(joined.locks[0].scope, Scope::new("model"));

    let second = command("model", &framed(&changes(&after_one, &after_two)));
    assert_eq!(reconnected.submit(&doc(), &session, second).expect("the kept lock still lets this session write"), Sequence(2));
    assert_eq!(reconnected.version(), 2);

    let boris = LiveClient::new(relay, doc(), Drawing::new_metric(), 0);
    join(&boris, "boris", LiveRole::Edit);
    let boris_session = boris.session().expect("boris joined");
    assert_eq!(
        boris.acquire(&doc(), &boris_session, &Scope::new("model"), 60_000),
        Err(SessionError::Locked { scope: Scope::new("model"), holder: craft_live::PeerId::new(session.as_str()) })
    );
}

/// Presence rides the same envelope: latest-wins per peer and kind, readable without a write
/// right, and a leave drops only the ephemeral values while the session stays.
#[test]
fn presence_is_latest_wins_and_leaves_the_session_alone() {
    let relay = MockRelay::new();
    let ann = LiveClient::new(relay.clone(), doc(), Drawing::new_metric(), 0);
    join(&ann, "ann", LiveRole::Edit);
    let session = ann.session().expect("ann joined");

    Presence::publish(&ann, &doc(), &session, "cursor", b"1,2".to_vec()).expect("publish");
    let snapshot = Presence::snapshot(&ann, &doc()).expect("snapshot");
    assert_eq!(snapshot.len(), 1);
    assert_eq!(snapshot[0].peer.display, "ann");
    assert_eq!(snapshot[0].peer.role, Role::Edit);
    assert_eq!(snapshot[0].kind, "cursor");
    assert_eq!(snapshot[0].payload, b"1,2");

    Presence::publish(&ann, &doc(), &session, "cursor", b"3,4".to_vec()).expect("replace");
    let snapshot = Presence::snapshot(&ann, &doc()).expect("snapshot");
    assert_eq!(snapshot.len(), 1, "latest wins per peer and kind");
    assert_eq!(snapshot[0].payload, b"3,4");

    Presence::leave(&ann, &doc(), &session).expect("presence leaves");
    assert!(Presence::snapshot(&ann, &doc()).expect("snapshot").is_empty());
    assert_eq!(ann.session(), Some(session), "the session itself stays");
}

/// The envelope is the host's whole wire vocabulary: one call and one answer round-trip byte for
/// byte, opaque payloads included.
#[test]
fn the_envelope_round_trips_for_the_host_wire() {
    let call = LiveCall::Submit {
        document: "plan.dxf".to_owned(),
        session: "session-1".to_owned(),
        body: LiveBody::Command { scope: "model".to_owned(), payload: vec![0, 1, 2, 255] },
    };
    let encoded = call.encode().expect("a call encodes");
    assert_eq!(LiveCall::decode(&encoded).expect("a call decodes"), call);

    let answer = LiveAnswer::Joined {
        session: "session-1".to_owned(),
        peer: LivePeer { id: "session-1".to_owned(), display: "ann".to_owned(), role: LiveRole::Edit, at: None },
        relay: "relay:plan.dxf".to_owned(),
        sequence: 3,
        replica: 0,
        resumed: true,
        tail: vec![LiveEntry { sequence: 3, body: LiveBody::Frame { bytes: vec![9, 8] } }],
        locks: vec![LiveLock { scope: "model".to_owned(), session: "session-1".to_owned(), expires_in_ms: 500 }],
    };
    let encoded = answer.encode().expect("an answer encodes");
    assert_eq!(LiveAnswer::decode(&encoded).expect("an answer decodes"), answer);
}

/// The `Texts` surface rides the same envelope: character operations merge in any order, a repeat
/// does not duplicate, and a text the relay never created is `Unknown`.
#[test]
fn a_text_converges_through_the_envelope() {
    let relay = MockRelay::new();
    let ann = LiveClient::new(relay.clone(), doc(), Drawing::new_metric(), 0);
    join(&ann, "ann", LiveRole::Edit);
    let bob = LiveClient::new(relay, doc(), Drawing::new_metric(), 0);
    join(&bob, "bob", LiveRole::Edit);

    let text = mtext_text_id(Handle(0x2A));
    assert_eq!(ann.text(&doc(), &text), Err(TextError::Unknown), "a text is created before it is read");
    Texts::create(&ann, &doc(), &text).expect("ann creates the text");

    let mut first = TextDraft::new(text.clone(), ReplicaId(1));
    let ops = first.append("hello");
    for op in &ops {
        ann.apply(&doc(), &text, op).expect("ann merges the op");
    }
    assert_eq!(Texts::text(&ann, &doc(), &text).expect("ann reads"), "hello");
    assert_eq!(Texts::text(&bob, &doc(), &text).expect("bob reads the same text"), "hello");

    // A second editor appends its own run, and a replay of the first editor's operations is
    // accepted without duplicating a character.
    let mut second = TextDraft::new(text.clone(), ReplicaId(2));
    for op in &second.append("!") {
        bob.apply(&doc(), &text, op).expect("bob merges its own run");
    }
    for op in &ops {
        bob.apply(&doc(), &text, op).expect("a repeat is accepted");
    }
    let from_bob = Texts::text(&bob, &doc(), &text).expect("bob reads");
    assert_eq!(from_bob, Texts::text(&ann, &doc(), &text).expect("ann reads"), "the engine converges");
    assert!(from_bob == "hello!" || from_bob == "!hello", "both runs survive: {from_bob}");
    assert_eq!(bob.version(), 0, "a text moves no version");

    // A wrong document belongs to nobody; the store refuses it before inventing a text.
    assert_eq!(Texts::text(&ann, &DocumentId::new("other.dxf"), &text), Err(TextError::Unknown));
}

/// A resolved string mirrors into the drawing's field, and the mirror moves no version: the
/// characters stay on the lock-free surface while geometry and style stay in the ordered change set.
#[test]
fn a_resolved_text_mirrors_into_the_drawing_and_moves_no_version() {
    use cadcraft_collab_client::{TextAddress, read_text};

    let relay = MockRelay::new();
    let handle = Handle(0x2A);
    let mut drawing = Drawing::new_metric();
    drawing.space_mut(&Space::Model).expect("model space").push(Entity::new(
        handle,
        EntityKind::MText(MText {
            insert: Vec3::ZERO,
            height: 2.5,
            width: 0.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: "old".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        }),
    ));
    let ann = LiveClient::new(relay, doc(), drawing, 0);
    join(&ann, "ann", LiveRole::Edit);

    let address = TextAddress::MText { handle };
    ann.mirror_text(&address, "new").expect("the resolved text mirrors");
    assert_eq!(read_text(&ann.drawing(), &address).as_deref(), Some("new"));
    assert_eq!(ann.version(), 0, "the mirror moves no version");
}
