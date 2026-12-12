//! The app's beat over the contract, over `craft_live`'s own `MockHub`.
//!
//! The relay shim adds what a CADCraft relay does on top of the hub: a command payload is
//! executed into the change-set frame it sequences, and a resume hands out only the tail this
//! session has not received. The room is written against the contract, so these tests exercise
//! the same join/feed/pump/resume path the app runs, with a link that can fail on demand.

use cadcraft_collab_client::{LiveRoom, RoomError, Status, Tick, Waiting};
use cadcraft_doc::geom::Vec3;
use cadcraft_doc::{Common, Drawing, EntityKind, Point, Space};
use craft_live::{DocumentId, Role};

use crate::live::MockRelay;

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

fn open(relay: &MockRelay, actor: &str, role: Role) -> (LiveRoom<MockRelay>, Option<Drawing>) {
    LiveRoom::open(relay.clone(), doc(), actor, role, Drawing::new_metric(), 0).expect("a fresh room opens")
}

/// Two rooms over one relay converge: the peer's command arrives through the tail, and the
/// adopting window sees the same model space.
#[test]
fn two_rooms_converge_through_the_tail() {
    let relay = MockRelay::new();
    let (mut ann, adopted) = open(&relay, "ann", Role::Edit);
    assert!(adopted.is_none(), "a fresh room has no history to adopt");
    let (mut bob, _) = open(&relay, "bob", Role::Edit);

    let engine = with_point(1.0);
    let tick = ann.tick(&engine).expect("ann's tick");
    assert!(tick.published);
    assert_eq!(tick.applied.as_ref().map(|d| d.space(&Space::Model)), Some(engine.space(&Space::Model)));
    assert_eq!(ann.version(), 1);
    assert_eq!(ann.status(), Status::InSync);

    let tick = bob.tick(&Drawing::new_metric()).expect("bob's tick");
    let applied = tick.applied.expect("bob adopts the peer's set");
    assert_eq!(applied.space(&Space::Model), engine.space(&Space::Model));
    assert_eq!(bob.version(), 1);
    assert!(!bob.needs_snapshot());
}

/// A broken link is reported as a link error, and a resume under the same session keeps the
/// replica and the drawing lock: the peer still cannot take the scope from the resumed room.
#[test]
fn a_reconnect_resumes_the_session_and_keeps_the_lock() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    let mut engine = with_point(1.0);
    assert!(ann.tick(&engine).expect("ann publishes").published);

    relay.set_down(true);
    assert!(matches!(ann.tick(&engine), Err(RoomError::Link(_))), "a dropped link is not a relay refusal");
    relay.set_down(false);

    let session = ann.session().clone();
    let (mut reconnected, adopted) =
        LiveRoom::resume(relay.clone(), doc(), "ann", Role::Edit, ann.drawing(), ann.version(), session).expect("the session resumes");
    assert!(adopted.is_none(), "nothing was sequenced while the link was down");

    engine.add(&Space::Model, Common::default(), point(2.0)).expect("a second point");
    let tick = reconnected.tick(&engine).expect("the resumed room feeds under its kept lock");
    assert!(tick.published);
    assert_eq!(reconnected.version(), 2);

    let (bob, adopted) = open(&relay, "bob", Role::Edit);
    let adopted = adopted.expect("a room with history adopts it on join");
    assert_eq!(adopted.space(&Space::Model), engine.space(&Space::Model));
    assert_eq!(bob.version(), 2);
}

/// A snapshot from before what the relay already handed this session is refused, not pretended
/// away; the right snapshot rejoins and the room keeps writing.
#[test]
fn resync_rejoins_under_the_session_and_a_stale_snapshot_is_refused() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    let engine = with_point(1.0);
    assert!(ann.tick(&engine).expect("ann publishes").published);

    assert!(matches!(ann.resync(Drawing::new_metric(), 0), Err(RoomError::Snapshot)), "a version-zero snapshot cannot rejoin a version-one session");

    ann.resync(engine.clone(), 1).expect("the snapshot rejoins");
    assert_eq!(ann.version(), 1);
    assert!(!ann.needs_snapshot());

    let mut engine = engine;
    engine.add(&Space::Model, Common::default(), point(2.0)).expect("a second point");
    assert!(ann.tick(&engine).expect("the resynced room feeds").published);
    assert_eq!(ann.version(), 2);
}

/// A viewer reads the room and never feeds it.
#[test]
fn a_viewer_does_not_feed_the_drawing() {
    let relay = MockRelay::new();
    let (mut viewer, _) = open(&relay, "vic", Role::View);
    assert_eq!(viewer.role(), Role::View);
    let tick = viewer.tick(&with_point(1.0)).expect("a viewer's tick");
    assert_eq!(tick, Tick::default(), "a viewer submits nothing");
    assert_eq!(viewer.version(), 0);

    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    assert!(ann.tick(&with_point(1.0)).expect("ann publishes").published);
    let tick = viewer.tick(&with_point(1.0)).expect("the viewer catches up");
    assert!(tick.applied.is_some());
    assert_eq!(viewer.version(), 1);
}

/// Presence is published through the same room and is what the participants window reads.
#[test]
fn presence_travels_between_rooms() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    let (mut bob, _) = open(&relay, "bob", Role::Edit);

    assert!(ann.announce("cursor", b"1,2".to_vec()).expect("ann publishes presence"));
    assert!(!ann.announce("cursor", b"1,2".to_vec()).expect("a repeated value is not sent again"));
    assert!(ann.announce("cursor", b"3,4".to_vec()).expect("a move is sent"));
    assert!(bob.announce("cursor", b"0,0".to_vec()).expect("bob publishes presence"));
    bob.tick(&Drawing::new_metric()).expect("a tick refreshes the snapshot");

    let rows = bob.presence();
    assert_eq!(rows.len(), 2, "both windows are in the room");
    let ann_row = rows.iter().find(|row| row.peer.display == "ann").expect("ann's row");
    assert_eq!(ann_row.peer.role, Role::Edit);
    assert_eq!(ann_row.peer.id.as_str(), ann.session().as_str());
}

/// The remainder of the table changes waits instead of being guessed: a layer creation is
/// reported by `diff_all`, and nothing is sent.
#[test]
fn a_table_change_waits_for_the_engine_registry() {
    let relay = MockRelay::new();
    let (mut ann, _) = open(&relay, "ann", Role::Edit);
    let mut engine = Drawing::new_metric();
    engine.layers.push(cadcraft_doc::Layer::new("Walls"));

    let tick = ann.tick(&engine).expect("a deferred tick is not an error");
    assert_eq!(tick.waiting, Some(Waiting::Tables));
    assert!(!tick.published);
    assert_eq!(ann.version(), 0);
}
