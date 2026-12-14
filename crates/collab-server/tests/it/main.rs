//! Conformance for the authoritative half: one version order, a request applied once, a snapshot
//! that resynchronises, a refused viewer and the presence channel the host stamps.

mod big;
mod cabinet;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cadcraft_collab::{Change, apply, diff};
use cadcraft_collab_client::{Driver, Event, Outcome, Participant, Role, Session, Status, TransportError};
use cadcraft_collab_server::{Entry, Net, Peer, RefusalReason, ReplayError, RetryWindow, Room, RoomLimits, Snapshot};
use cadcraft_doc::geom::Vec3;
use cadcraft_doc::{Common, Drawing, EntityKind, Point, Space};

fn point(x: f64) -> EntityKind {
    EntityKind::Point(Point { p: Vec3::new(x, 0.0, 0.0), angle: 0.0 })
}

fn count(drawing: &Drawing) -> usize {
    drawing.space(&Space::Model).map_or(0, |space| space.len())
}

fn points(drawing: &mut Drawing, payload: &str) -> Result<Vec<Change>, String> {
    let x: f64 = payload.parse().map_err(|_| format!("`{payload}` is not a coordinate"))?;
    let before = drawing.clone();
    drawing.add(&Space::Model, Common::default(), point(x)).map_err(|error| error.to_string())?;
    diff(&before, drawing, &Space::Model).map_err(|error| error.to_string())
}

fn room() -> Room {
    Room::new(Drawing::new_metric(), points)
}

/// A command that adds `payload` points at once, so one change set can be as large as a test asks.
fn bulk(drawing: &mut Drawing, payload: &str) -> Result<Vec<Change>, String> {
    let count: usize = payload.parse().map_err(|_| format!("`{payload}` is not a count"))?;
    let before = drawing.clone();
    for index in 0..count {
        drawing.add(&Space::Model, Common::default(), point(index as f64)).map_err(|error| error.to_string())?;
    }
    diff(&before, drawing, &Space::Model).map_err(|error| error.to_string())
}

fn peer(actor: &str, window: &str, role: Role) -> Peer {
    Peer::new(actor, window, role)
}

fn editor(actor: &str) -> Peer {
    peer(actor, "w1", Role::Editor)
}

fn joined(room: &mut Room, peer: Peer) -> Snapshot {
    room.join(peer)
}

#[test]
fn a_request_is_applied_once_and_its_retry_replays_the_answer() {
    let mut room = room();
    let ann = editor("ann");
    let _ = joined(&mut room, ann.clone());

    let first = room.submit(&ann, "a1", "1.0").expect("the command runs");
    assert_eq!((first.version, first.replayed), (1, false));
    assert_eq!(count(room.drawing()), 1);

    let retry = room.submit(&ann, "a1", "1.0").expect("the window answers");
    assert_eq!((retry.version, retry.replayed), (1, true));
    assert_eq!(retry.changes, first.changes, "the same change set comes back");
    assert_eq!(room.version(), 1);
    assert_eq!(count(room.drawing()), 1, "the command did not run twice");
    assert_eq!(room.held_answers(), 1);
}

#[test]
fn a_viewer_is_refused_before_the_command_runs() {
    let runs = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&runs);
    let executor = move |drawing: &mut Drawing, payload: &str| {
        counter.fetch_add(1, Ordering::Relaxed);
        points(drawing, payload)
    };
    let mut room = Room::new(Drawing::new_metric(), executor);
    let bob = peer("bob", "w1", Role::Viewer);
    let _ = joined(&mut room, bob.clone());

    let refusal = room.submit(&bob, "a1", "1.0").expect_err("a viewer may not write");
    assert_eq!(refusal.id, "a1");
    assert_eq!(refusal.reason, cadcraft_collab_server::RefusalReason::Forbidden);
    assert_eq!(runs.load(Ordering::Relaxed), 0, "the executor never sees a viewer's request");
    assert_eq!(room.version(), 0);
}

#[test]
fn a_refused_command_leaves_the_room_at_its_version() {
    let mut room = room();
    let ann = editor("ann");
    let _ = joined(&mut room, ann.clone());

    let refusal = room.submit(&ann, "a1", "not a coordinate").expect_err("the command refuses");
    assert!(matches!(refusal.reason, cadcraft_collab_server::RefusalReason::Refused(_)));
    assert_eq!(room.version(), 0);
    assert_eq!(room.held_answers(), 0, "a refused request did not enter the window");

    let applied = room.submit(&ann, "a1", "1.0").expect("the same id may run after a refusal");
    assert_eq!((applied.version, applied.replayed), (1, false));
}

#[test]
fn an_operation_over_the_entity_cap_changes_nothing() {
    let mut room = Room::with_limits(Drawing::new_metric(), bulk, RetryWindow::default(), RoomLimits { max_entities_per_operation: 5 });
    let ann = editor("ann");
    let _ = joined(&mut room, ann.clone());

    let at_cap = room.submit(&ann, "a1", "5").expect("a set at the cap runs");
    assert_eq!((at_cap.version, at_cap.changes.len()), (1, 5));
    assert_eq!(count(room.drawing()), 5);

    let refusal = room.submit(&ann, "a2", "6").expect_err("a set over the cap is refused");
    assert_eq!(refusal.reason, RefusalReason::TooLarge { entities: 6, limit: 5 });
    assert_eq!(room.version(), 1, "a refused command moves no version");
    assert_eq!(count(room.drawing()), 5, "the drawing is put back, entity for entity");
    assert_eq!(room.held_answers(), 1, "a refused request enters no retry window");

    let after = room.submit(&ann, "a2", "4").expect("the same id may run smaller after a refusal");
    assert_eq!((after.version, after.changes.len()), (2, 4));
    assert_eq!(count(room.drawing()), 9);
}

#[test]
fn a_snapshot_carries_the_version_and_the_drawing() {
    let mut room = room();
    let ann = editor("ann");
    let _ = joined(&mut room, ann.clone());
    room.submit(&ann, "a1", "1.0").expect("first");
    room.submit(&ann, "a2", "2.0").expect("second");

    let snapshot = room.snapshot();
    assert_eq!(snapshot.version, 2);
    assert_eq!(count(&snapshot.drawing), 2);

    let restored = Room::from_snapshot(snapshot.clone(), points);
    assert_eq!(restored.version(), 2);
    assert_eq!(restored.drawing(), &snapshot.drawing);
    assert_eq!(restored.held_answers(), 0, "a restore without a journal starts with an empty window");
}

#[test]
fn an_evicted_answer_is_executed_again_after_the_window_passes() {
    let mut room = Room::with_window(Drawing::new_metric(), points, RetryWindow::with_capacity(1));
    let ann = editor("ann");
    let _ = joined(&mut room, ann.clone());
    room.submit(&ann, "a1", "1.0").expect("first");
    room.submit(&ann, "a2", "2.0").expect("second");

    let old = room.submit(&ann, "a1", "1.0").expect("the window no longer holds a1");
    assert_eq!((old.version, old.replayed), (3, false));
    assert_eq!(count(room.drawing()), 3, "an identifier outside the window is a new request");
}

#[test]
fn an_unknown_peer_cannot_write_or_announce() {
    let mut room = room();
    let ghost = editor("ghost");

    let refusal = room.submit(&ghost, "a1", "1.0").expect_err("not in the room");
    assert_eq!(refusal.reason, cadcraft_collab_server::RefusalReason::NotInSession);
    assert_eq!(room.announce(&ghost, Participant::new("ghost", "w1"), 0), Err(cadcraft_collab_server::RefusalReason::NotInSession));
}

#[test]
fn the_host_stamps_actor_window_and_role_on_presence() {
    let mut room = room();
    let ann = editor("ann");
    let bob = peer("bob", "w1", Role::Viewer);
    let _ = joined(&mut room, ann.clone());
    let _ = joined(&mut room, bob.clone());

    let mut spoofed = Participant::new("ann", "another-window");
    spoofed.role = Role::Editor;
    spoofed.space = "Sheet".into();
    let stamped = room.announce(&bob, spoofed, 1_000).expect("a viewer may publish presence");
    assert_eq!((stamped.actor.as_str(), stamped.window.as_str()), ("bob", "w1"), "the payload cannot name another window");
    assert_eq!(stamped.role, Role::Viewer, "the role comes from the host, not the body");

    let visible = room.visible(1_000);
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].actor, "bob");
    assert_eq!(visible[0].role, Role::Viewer);
    assert_eq!(visible[0].space, "Sheet");

    let mut move_ann = Participant::new("ann", "w1");
    move_ann.cursor = Some([3.0, 4.0]);
    room.announce(&ann, move_ann, 1_100).expect("an editor may publish too");
    assert_eq!(room.visible(1_100).len(), 2);
}

#[test]
fn presence_expires_and_a_leave_removes_it_at_once() {
    let mut room = room();
    let ann = editor("ann");
    let _ = joined(&mut room, ann.clone());
    room.announce(&ann, Participant::new("ann", "w1"), 1_000).expect("announced");

    assert_eq!(room.visible(1_000).len(), 1);
    assert_eq!(room.visible(31_000).len(), 0, "the answer is older than the time to live");
    assert_eq!(room.expire(31_000), 1);

    room.announce(&ann, Participant::new("ann", "w1"), 32_000).expect("announced again");
    assert!(room.leave("ann", "w1"));
    assert!(room.visible(32_000).is_empty(), "a leave does not wait for the time to live");
    assert!(!room.leave("ann", "w1"), "leaving twice removes nothing");
}

#[test]
fn two_sessions_converge_through_one_room() {
    let net = Net::new(room());
    let ann = net.join(editor("ann"), 0);
    let bob = net.join(editor("bob"), 0);
    let ann_snapshot = ann.snapshot();
    let bob_snapshot = bob.snapshot();
    let mut ann_session = Session::new(Driver::new(ann_snapshot.drawing, ann_snapshot.version), ann);
    let mut bob_session = Session::new(Driver::new(bob_snapshot.drawing, bob_snapshot.version), bob);

    ann_session.submit("a1", "1.0").expect("the request reaches the room");
    assert_eq!(ann_session.poll(), vec![Outcome::Event(Event::Applied { version: 1 })]);
    assert_eq!(bob_session.poll(), vec![Outcome::Event(Event::Applied { version: 1 })]);

    assert_eq!(net.version(), 1);
    assert_eq!(ann_session.driver().drawing().space(&Space::Model), bob_session.driver().drawing().space(&Space::Model));
    assert_eq!(count(ann_session.driver().drawing()), 1);
    assert_eq!(ann_session.driver().status(), Status::InSync);
    assert_eq!(bob_session.driver().status(), Status::InSync);
}

#[test]
fn a_reconnect_resends_the_unanswered_request_and_the_room_replays_it() {
    let net = Net::new(room());
    let ann = editor("ann");
    let link = net.join(ann.clone(), 0);
    let start = link.snapshot();
    let mut session = Session::new(Driver::new(start.drawing, start.version), link);

    session.submit("a1", "1.0").expect("first");
    assert_eq!(session.poll(), vec![Outcome::Event(Event::Applied { version: 1 })]);
    session.submit("a2", "2.0").expect("second");

    // The old link dropped its queued answer; the reconnect resends the same identifier.
    let link = net.join(ann, 1_000);
    session.reconnect(link).expect("the next link dials");
    assert_eq!(session.poll(), vec![Outcome::Event(Event::Applied { version: 2 })]);
    assert_eq!(net.version(), 2, "the replay did not move the room again");
    assert_eq!(count(session.driver().drawing()), 2, "the command ran once");
    assert_eq!(session.driver().status(), Status::InSync);
}

#[test]
fn a_gap_is_repaired_by_the_room_snapshot() {
    let net = Net::new(room());
    let ann = net.join(editor("ann"), 0);
    let ann_start = ann.snapshot();
    let mut ann_session = Session::new(Driver::new(ann_start.drawing, ann_start.version), ann);
    ann_session.submit("a1", "1.0").expect("first");
    assert_eq!(ann_session.poll().len(), 1);

    // bob joins the room at version 1 but starts a replica at version 0: version 1 was missed.
    let bob = net.join(editor("bob"), 0);
    let bob_handle = bob.clone();
    let mut bob_session = Session::new(Driver::new(Drawing::new_metric(), 0), bob);
    ann_session.submit("a2", "2.0").expect("second");
    assert_eq!(bob_session.poll(), vec![Outcome::Resync { expected: 1, got: 2 }]);
    assert_eq!(bob_session.driver().status(), Status::Pending);

    let snapshot = bob_handle.snapshot();
    bob_session.resync(snapshot.drawing, snapshot.version).expect("the room snapshot replaces the replica");
    assert_eq!(bob_session.driver().version(), 2);
    assert_eq!(bob_session.driver().status(), Status::InSync);
    assert_eq!(count(bob_session.driver().drawing()), 2);
}

#[test]
fn presence_is_fanned_out_to_the_other_windows() {
    let net = Net::new(room());
    let ann = net.join(editor("ann"), 0);
    let bob = net.join(peer("bob", "w1", Role::Viewer), 0);

    let mut view = Participant::new("ann", "w1");
    view.cursor = Some([1.0, 2.0]);
    ann.announce(view, 1_000).expect("ann may publish");
    let seen = bob.presence();
    assert_eq!(seen.len(), 1);
    let cadcraft_collab_server::PresenceEvent::Updated(seen) = &seen[0] else { panic!("an update was expected") };
    assert_eq!((seen.actor.as_str(), seen.role), ("ann", Role::Editor));
    assert_eq!(seen.cursor, Some([1.0, 2.0]));

    bob.announce(Participant::new("bob", "w1"), 1_100).expect("a viewer may publish");
    let seen = ann.presence();
    let cadcraft_collab_server::PresenceEvent::Updated(seen) = &seen[0] else { panic!("an update was expected") };
    assert_eq!(seen.role, Role::Viewer, "the host stamps the viewer role");

    assert!(bob.leave());
    let seen = ann.presence();
    assert_eq!(seen, vec![cadcraft_collab_server::PresenceEvent::Left { actor: "bob".into(), window: "w1".into() }]);
    assert_eq!(net.visible(1_100).len(), 1, "only ann is still present");
}

#[test]
fn a_left_link_reports_closed_and_keeps_the_outbox() {
    let net = Net::new(room());
    let link = net.join(editor("ann"), 0);
    let start = link.snapshot();
    let mut session = Session::new(Driver::new(start.drawing, start.version), link.clone());

    assert!(link.leave());
    assert_eq!(session.submit("a1", "1.0"), Err(TransportError::Closed));
    assert_eq!(session.driver().status(), Status::Offline);
    assert_eq!(session.driver().outbox(), ["a1"]);
    assert_eq!(net.version(), 0);
}

#[test]
fn every_committed_version_is_journaled_once() {
    let mut room = room();
    let ann = editor("ann");
    let _ = joined(&mut room, ann.clone());
    room.submit(&ann, "a1", "1.0").expect("first");
    assert_eq!((room.journal().head(), room.journal().len()), (1, 1));

    room.submit(&ann, "a1", "1.0").expect("the window replays");
    assert_eq!(room.journal().len(), 1, "a retry does not add a version");

    room.submit(&ann, "a2", "not a coordinate").expect_err("the command refuses");
    assert_eq!(room.journal().len(), 1, "a refusal does not add a version");

    room.submit(&ann, "a3", "2.0").expect("a fresh request");
    assert_eq!((room.journal().head(), room.journal().len()), (2, 2), "the versions stay contiguous");
}

#[test]
fn a_replica_catches_up_from_the_journal() {
    let mut room = room();
    let ann = editor("ann");
    let _ = joined(&mut room, ann.clone());
    let start = room.snapshot();
    room.submit(&ann, "a1", "1.0").expect("first");
    room.submit(&ann, "a2", "2.0").expect("second");

    let changes = room.since(start.version).expect("the tail is held");
    let mut replica = start.drawing;
    apply(&mut replica, &changes).expect("the same change sets apply");
    assert_eq!(replica.space(&Space::Model), room.drawing().space(&Space::Model));
    assert_eq!((room.since(2), room.since(3)), (Ok(Vec::new()), Err(ReplayError::Gap { expected: 2, got: 3 })));
}

#[test]
fn a_checkpoint_and_the_journal_restore_the_room() {
    let mut room = room();
    let ann = editor("ann");
    let _ = joined(&mut room, ann.clone());
    room.submit(&ann, "a1", "1.0").expect("first");
    let checkpoint = room.snapshot();
    room.submit(&ann, "a2", "2.0").expect("second");
    let tail = room.entries_since(checkpoint.version).expect("the tail is held");
    assert_eq!(tail.len(), 1);

    let restored = Room::restore(checkpoint, &tail, points).expect("the checkpoint and the tail restore the room");
    assert_eq!(restored.version(), 2);
    assert_eq!(restored.drawing(), room.drawing());
    assert_eq!(restored.journal().len(), 1, "the restored journal continues after the checkpoint");
    assert_eq!(restored.since(1).map(|changes| changes.len()), Ok(1));

    let broken = [Entry { version: 4, changes: Vec::new() }];
    assert!(matches!(Room::restore(room.snapshot(), &broken, points), Err(ReplayError::Gap { expected: 3, got: 4 })));
}

#[test]
fn a_checkpoint_is_written_outside_the_room_lock() {
    let net = Net::new(room());
    let ann = net.join(editor("ann"), 0);
    let start = ann.snapshot();
    let mut session = Session::new(Driver::new(start.drawing, start.version), ann);
    session.submit("a1", "1.0").expect("first");
    assert_eq!(session.poll().len(), 1);

    // The writer runs after the lock is released: calling back into the network would deadlock if
    // the room were still held, and the snapshot itself must be the version the room reached.
    let mut written = None;
    let current = net.checkpoint(|snapshot| {
        written = Some((snapshot.version, count(&snapshot.drawing)));
        net.version()
    });
    assert_eq!(current, 1);
    assert_eq!(written, Some((1, 1)));
    assert_eq!(net.entries_since(0).map(|entries| entries.len()), Ok(1));
}

mod host;
mod journal;
mod live;
mod metrics;
mod snapshot;
mod store;
mod visible;
