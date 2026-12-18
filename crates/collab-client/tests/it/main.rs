mod cabinet;
mod live;
mod room;
mod transport;

use cadcraft_collab::{Change, diff};
use cadcraft_doc::geom::Vec3;
use cadcraft_doc::{Common, Drawing, EntityKind, Handle, Point, Space};

use cadcraft_collab_client::{
    Channel, Driver, DriverError, Event, HostBridge, HostLink, Inbox, Incoming, Loopback, Outcome, Outgoing, Session, Status, TransportError,
};

fn point(x: f64) -> EntityKind {
    EntityKind::Point(Point { p: Vec3::new(x, 0.0, 0.0), angle: 0.0 })
}

fn with_point(x: f64) -> Drawing {
    let mut drawing = Drawing::new_metric();
    drawing.add(&Space::Model, Common::default(), point(x)).unwrap();
    drawing
}

fn changes(before: &Drawing, after: &Drawing) -> Vec<cadcraft_collab::Change> {
    diff(before, after, &Space::Model).unwrap()
}

#[test]
fn an_answer_brings_the_replica_to_the_server_state() {
    let before = Drawing::new_metric();
    let after = with_point(1.0);
    let answer = changes(&before, &after);
    let mut driver = Driver::new(before, 0);

    assert_eq!(driver.answer(1, &answer, None).unwrap(), Event::Applied { version: 1 });
    assert_eq!(driver.version(), 1);
    assert_eq!(driver.status(), Status::InSync);
    assert_eq!(driver.drawing().space(&Space::Model), after.space(&Space::Model));
}

#[test]
fn a_gap_asks_for_a_resync_instead_of_guessing() {
    let before = Drawing::new_metric();
    let after = with_point(1.0);
    let answer = changes(&before, &after);
    let mut driver = Driver::new(before, 0);

    let result = driver.answer(2, &answer, None);
    assert_eq!(result, Err(DriverError::Gap { expected: 1, got: 2 }));
    assert_eq!(driver.version(), 0);
    assert_eq!(driver.status(), Status::Pending);
    assert!(driver.drawing().space(&Space::Model).is_some_and(|space| space.is_empty()), "a gap changes nothing");
}

#[test]
fn a_repeated_answer_is_ignored_and_still_empties_its_request() {
    let before = Drawing::new_metric();
    let after = with_point(1.0);
    let answer = changes(&before, &after);
    let mut driver = Driver::new(before, 0);
    driver.enqueue("a1");
    driver.answer(1, &answer, Some("a1")).unwrap();

    assert_eq!(driver.answer(1, &answer, None).unwrap(), Event::Repeated { version: 1 });
    assert_eq!(driver.version(), 1);
    assert_eq!(driver.outbox().len(), 0);
}

#[test]
fn an_answer_empties_only_its_own_request() {
    let before = Drawing::new_metric();
    let after = with_point(1.0);
    let answer = changes(&before, &after);
    let mut driver = Driver::new(before, 0);
    driver.enqueue("a1");
    driver.enqueue("a2");
    assert_eq!(driver.status(), Status::Pending);

    driver.answer(1, &answer, Some("a1")).unwrap();

    assert_eq!(driver.outbox().len(), 1);
    assert_eq!(driver.outbox()[0], "a2");
    assert_eq!(driver.status(), Status::Pending);
}

#[test]
fn an_unanswered_request_keeps_the_session_pending() {
    let before = Drawing::new_metric();
    let after = with_point(1.0);
    let answer = changes(&before, &after);
    let mut driver = Driver::new(before, 0);
    driver.enqueue("a1");

    driver.broadcast(1, &answer).unwrap();
    assert_eq!(driver.version(), 1);
    assert_eq!(driver.status(), Status::Pending);

    assert_eq!(driver.reject("a1"), Event::Rejected);
    assert_eq!(driver.status(), Status::InSync);
}

#[test]
fn a_snapshot_replaces_the_replica_and_clears_a_poisoned_one() {
    let before = Drawing::new_metric();
    let mut after = with_point(1.0);
    let mut driver = Driver::new(before, 0);

    // An answer that does not fit: no such entity. The replica is poisoned afterwards.
    let remove = cadcraft_collab::Change::EntityDelete { handle: cadcraft_doc::Handle(999) };
    assert!(matches!(driver.answer(1, &[remove], None), Err(DriverError::Change(_))));
    assert_eq!(driver.status(), Status::Error);
    assert_eq!(driver.answer(2, &[], None), Err(DriverError::Poisoned));

    driver.resync(after.clone(), 7);
    assert_eq!(driver.version(), 7);
    assert_eq!(driver.status(), Status::InSync);
    assert_eq!(driver.drawing().space(&Space::Model), after.space(&Space::Model));

    // The replica works again after the snapshot.
    let before = driver.drawing().clone();
    after.add(&Space::Model, Common::default(), point(2.0)).unwrap();
    driver.answer(8, &changes(&before, &after), None).unwrap();
    assert_eq!(driver.version(), 8);
}

#[test]
fn a_failed_session_needs_a_snapshot_before_more_answers() {
    let mut driver = Driver::new(Drawing::new_metric(), 0);
    driver.failed();
    assert_eq!(driver.status(), Status::Error);
    assert_eq!(driver.answer(1, &[], None), Err(DriverError::Poisoned));

    driver.resync(Drawing::new_metric(), 3);
    assert_eq!(driver.status(), Status::InSync);
    assert_eq!(driver.version(), 3);
}

#[test]
fn a_transport_closing_does_not_lose_the_outbox() {
    let before = Drawing::new_metric();
    let mut driver = Driver::new(before, 0);
    driver.enqueue("a1");

    driver.disconnected();
    assert_eq!(driver.status(), Status::Offline);
    assert_eq!(driver.outbox().len(), 1);
    assert_eq!(driver.outbox()[0], "a1");

    driver.reconnecting();
    assert_eq!(driver.status(), Status::Connecting);
    assert_eq!(driver.outbox().len(), 1);
    assert_eq!(driver.outbox()[0], "a1");
}

/// Queueing changes the outbox, not the connection: a session that is still dialling keeps
/// saying so until the room answers, even when a request is already waiting.
#[test]
fn queueing_while_connecting_keeps_the_connecting_state() {
    let mut driver = Driver::connecting(Drawing::new_metric(), 0);
    driver.enqueue("a1");
    assert_eq!(driver.status(), Status::Connecting, "an enqueue is not a connection event");
    assert_eq!(driver.outbox().len(), 1);

    // An answer still settles it, including a repeated one that changes nothing.
    assert_eq!(driver.answer(0, &[], Some("a1")).unwrap(), Event::Repeated { version: 0 });
    assert_eq!(driver.status(), Status::InSync);
}

#[test]
fn a_request_reaches_the_room_and_its_answer_moves_the_replica() {
    let before = Drawing::new_metric();
    let after = with_point(1.0);
    let mut session = Session::new(Driver::new(before.clone(), 0), Loopback::new());

    session.submit("a1", "LINE 0,0 10,10").unwrap();
    assert_eq!(session.driver().status(), Status::Pending);
    let sent = session.transport_mut().requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].id, "a1");
    assert_eq!(sent[0].payload, "LINE 0,0 10,10", "the transport carries the payload untouched");

    session.transport_mut().answer(1, &changes(&before, &after), Some("a1"));

    assert_eq!(session.poll(), vec![Outcome::Event(Event::Applied { version: 1 })]);
    assert_eq!(session.driver().version(), 1);
    assert!(session.driver().outbox().is_empty());
    assert_eq!(session.driver().status(), Status::InSync);
    assert_eq!(session.driver().drawing().space(&Space::Model), after.space(&Space::Model));
}

#[test]
fn a_closed_link_keeps_the_outbox_and_a_reconnect_resends_it_in_order() {
    let mut session = Session::new(Driver::new(Drawing::new_metric(), 0), Loopback::new());
    session.submit("a1", "one").unwrap();
    assert_eq!(session.transport_mut().requests().len(), 1);

    session.transport_mut().close();
    assert_eq!(session.submit("a2", "two"), Err(TransportError::Closed));
    assert_eq!(session.driver().status(), Status::Offline);
    let outbox = session.driver().outbox();
    assert_eq!(outbox.len(), 2);
    assert_eq!(outbox[0], "a1");
    assert_eq!(outbox[1], "a2");

    session.reconnect(Loopback::new()).unwrap();
    let resent = session.transport_mut().requests();
    assert_eq!(resent.iter().map(|request| request.id.as_str()).collect::<Vec<_>>(), ["a1", "a2"]);
    assert_eq!(session.driver().status(), Status::Connecting, "pending until the room answers");
}

#[test]
fn an_answer_beyond_the_next_version_asks_for_a_snapshot() {
    let before = Drawing::new_metric();
    let after = with_point(1.0);
    let mut session = Session::new(Driver::new(before.clone(), 0), Loopback::new());

    session.transport_mut().answer(5, &changes(&before, &after), None);

    assert_eq!(session.poll(), vec![Outcome::Resync { expected: 1, got: 5 }]);
    assert_eq!(session.driver().version(), 0);
    assert_eq!(session.driver().status(), Status::Pending, "a gap leaves the replica where it was");
}

#[test]
fn a_snapshot_puts_the_replica_back_in_step_and_resends_the_outbox() {
    let mut session = Session::new(Driver::new(Drawing::new_metric(), 0), Loopback::new());
    session.submit("a1", "one").unwrap();
    session.transport_mut().close();
    assert_eq!(session.submit("a2", "two"), Err(TransportError::Closed));

    let snapshot = with_point(1.0);
    session.reconnect(Loopback::new()).unwrap();
    let _ = session.transport_mut().requests();

    session.resync(snapshot.clone(), 9).unwrap();
    let resent = session.transport_mut().requests();
    assert_eq!(resent.iter().map(|request| request.id.as_str()).collect::<Vec<_>>(), ["a1", "a2"]);
    assert_eq!(session.driver().version(), 9);
    assert_eq!(session.driver().drawing().space(&Space::Model), snapshot.space(&Space::Model));
    assert_eq!(session.driver().status(), Status::Pending, "two requests still wait");

    // The room answers the repeated ids from its window; the replica does not move again.
    session.transport_mut().answer(9, &[], Some("a1"));
    session.transport_mut().answer(9, &[], None);
    assert_eq!(session.poll(), vec![Outcome::Event(Event::Repeated { version: 9 }), Outcome::Event(Event::Repeated { version: 9 })]);
    let outbox = session.driver().outbox();
    assert_eq!(outbox.len(), 1);
    assert_eq!(outbox[0], "a2");
}

#[test]
fn a_refused_request_leaves_the_outbox_and_is_not_resent() {
    let mut session = Session::new(Driver::new(Drawing::new_metric(), 0), Loopback::new());
    session.submit("a1", "one").unwrap();

    assert_eq!(session.refuse("a1"), Event::Rejected);
    assert!(session.driver().outbox().is_empty());
    assert_eq!(session.driver().status(), Status::InSync);

    let _ = session.transport_mut().requests();
    session.reconnect(Loopback::new()).unwrap();
    assert!(session.transport_mut().requests().is_empty(), "a refusal is final");
}

#[test]
fn a_gap_keeps_the_replica_catching_up_until_a_snapshot() {
    let before = Drawing::new_metric();
    let after = with_point(1.0);
    let mut driver = Driver::new(before.clone(), 0);
    driver.enqueue("a1");

    assert!(matches!(driver.answer(2, &changes(&before, &after), None), Err(DriverError::Gap { .. })));
    assert_eq!(driver.status(), Status::Pending);

    driver.reject("a1");
    assert_eq!(driver.status(), Status::Pending, "an empty outbox does not catch the replica up");

    driver.resync(Drawing::new_metric(), 2);
    assert_eq!(driver.status(), Status::InSync);
}

#[test]
fn a_late_gap_does_not_hide_an_offline_session() {
    let before = Drawing::new_metric();
    let after = with_point(1.0);
    let mut driver = Driver::new(before.clone(), 0);
    driver.disconnected();

    assert!(matches!(driver.answer(2, &changes(&before, &after), None), Err(DriverError::Gap { .. })));
    assert_eq!(driver.status(), Status::Offline, "a gap does not open a closed link");
}

#[test]
fn a_delayed_version_does_not_clear_a_gap() {
    let before = Drawing::new_metric();
    let mut driver = Driver::new(before.clone(), 0);
    let two = changes(&before, &with_point(2.0));
    let one = changes(&before, &with_point(1.0));

    assert!(matches!(driver.answer(2, &two, None), Err(DriverError::Gap { .. })));
    assert_eq!(driver.answer(1, &one, None).unwrap(), Event::Applied { version: 1 });
    assert_eq!(driver.status(), Status::Pending, "version 2 was discarded; a late version 1 is not catching up");

    driver.resync(with_point(2.0), 2);
    assert_eq!(driver.status(), Status::InSync);
}

#[test]
fn a_repeated_answer_settles_a_reconnecting_session() {
    let mut session = Session::new(Driver::new(Drawing::new_metric(), 0), Loopback::new());
    session.submit("a1", "one").unwrap();
    session.transport_mut().close();
    session.reconnect(Loopback::new()).unwrap();
    assert_eq!(session.driver().status(), Status::Connecting);

    // The room answered the resent id from its window: a repeated version is still server contact.
    session.transport_mut().answer(0, &[], Some("a1"));
    assert_eq!(session.poll(), vec![Outcome::Event(Event::Repeated { version: 0 })]);
    assert_eq!(session.driver().status(), Status::InSync);
}

#[test]
fn a_poisoned_replica_needs_a_snapshot_after_a_reconnect() {
    let mut driver = Driver::new(Drawing::new_metric(), 0);
    driver.failed();
    driver.disconnected();
    driver.reconnecting();

    assert!(driver.needs_snapshot(), "a reconnect does not repair a poisoned replica");
    driver.resync(Drawing::new_metric(), 3);
    assert!(!driver.needs_snapshot());
}

/// A poison set by a change set that does not fit must not be hidden by the connection state: a
/// reconnect and a refused request used to leave the indicator on "synced" while every answer
/// still failed.
#[test]
fn a_poisoned_replica_stays_in_error_through_a_reconnect_and_a_refusal() {
    let mut driver = Driver::new(Drawing::new_metric(), 0);
    driver.enqueue("a1");
    let bad = vec![Change::EntityDelete { handle: Handle(99) }];
    assert!(matches!(driver.answer(1, &bad, None), Err(DriverError::Change(_))));
    assert_eq!(driver.status(), Status::Error);

    driver.disconnected();
    assert_eq!(driver.status(), Status::Error, "a closed link does not make a poisoned replica usable");
    driver.reconnecting();
    assert_eq!(driver.status(), Status::Error, "dialling does not make a poisoned replica usable");

    driver.reject("a1");
    assert_eq!(driver.status(), Status::Error, "an emptied outbox does not report a synced replica");
    assert!(driver.needs_snapshot());

    driver.resync(Drawing::new_metric(), 2);
    assert_eq!(driver.status(), Status::InSync, "a snapshot is the repair");
}

/// Presence is latest-wins per window: a second answer from the same window replaces the first
/// instead of adding a second row.
#[test]
fn the_latest_presence_answer_per_window_wins() {
    use cadcraft_collab_client::{Participant, Presence, Role};
    use std::time::Duration;

    let mut presence = Presence::new(Duration::from_secs(30));
    let mut ann = Participant::new("ann", "w1");
    ann.space = "Model".into();
    assert_eq!(presence.publish(ann, 1_000), None, "the first answer is a join");

    let mut moved = Participant::new("ann", "w1");
    moved.space = "Sheet".into();
    moved.role = Role::Viewer;
    let replaced = presence.publish(moved, 1_200).expect("the earlier answer");
    assert_eq!(replaced.space, "Model");
    assert_eq!(presence.len(), 1);

    let visible: Vec<_> = presence.visible(1_300).collect();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].space, "Sheet");
    assert_eq!(visible[0].role, Role::Viewer);
}

/// One person with two windows is two participants: closing one leaves the other in the list.
#[test]
fn one_persons_windows_are_separate_participants() {
    use cadcraft_collab_client::{Participant, Presence};
    use std::time::Duration;

    let mut presence = Presence::new(Duration::from_secs(30));
    presence.publish(Participant::new("ann", "w1"), 0);
    presence.publish(Participant::new("ann", "w2"), 0);
    presence.publish(Participant::new("bob", "w1"), 0);
    assert_eq!(presence.visible(0).count(), 3);

    assert_eq!(presence.remove("ann", "w1").map(|p| p.window), Some("w1".to_string()));
    let left: Vec<_> = presence.visible(0).map(|p| (p.actor.as_str(), p.window.as_str())).collect();
    assert_eq!(left, [("ann", "w2"), ("bob", "w1")]);
}

/// A window that stopped sending answers disappears after the time to live, without a leave.
#[test]
fn presence_expires_without_a_leave_message() {
    use cadcraft_collab_client::{Participant, Presence};
    use std::time::Duration;

    let mut presence = Presence::new(Duration::from_secs(30));
    presence.publish(Participant::new("ann", "w1"), 1_000);
    assert_eq!(presence.len(), 1);
    assert_eq!(presence.visible(30_999).count(), 1, "younger than the time to live");
    assert_eq!(presence.visible(31_000).count(), 0, "the answer is too old to show");
    assert_eq!(presence.expire(31_000), 1, "and the store drops it");
    assert!(presence.is_empty());
    assert_eq!(presence.expire(31_000), 0, "expiring twice drops nothing more");
}

/// A participant starts as an editor in model space on layer 0, so a window that joins before
/// naming its view is still drawable and safe to show.
#[test]
fn a_new_participant_has_a_usable_default_view() {
    use cadcraft_collab_client::{Participant, Role};

    let participant = Participant::new("ann", "w1");
    assert_eq!(participant.actor, "ann");
    assert_eq!(participant.name, "ann");
    assert_eq!(participant.role, Role::Editor);
    assert_eq!(participant.role.word(), "editor");
    assert_eq!(participant.space, "Model");
    assert_eq!(participant.layer, "0");
    assert_eq!(participant.cursor, None);
    assert_eq!(Role::Viewer.word(), "viewer");
}

/// A host link that records what a front end would post, shared with the test. It can be closed
/// and reopened without changing the session's transport type, as a reconnecting host does.
#[derive(Clone)]
struct Recording {
    sent: std::sync::Arc<std::sync::Mutex<Vec<Outgoing>>>,
    open: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Default for Recording {
    fn default() -> Self {
        Recording { sent: std::sync::Arc::default(), open: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)) }
    }
}

impl Recording {
    fn closed() -> Self {
        let link = Recording::default();
        link.open.store(false, std::sync::atomic::Ordering::Relaxed);
        link
    }

    fn reopen(&self) {
        self.open.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    fn sent(&self) -> Vec<Outgoing> {
        self.sent.lock().unwrap().clone()
    }
}

impl HostLink for Recording {
    fn post(&mut self, id: &str, payload: &str) -> Result<(), TransportError> {
        if !self.open.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(TransportError::Closed);
        }
        self.sent.lock().unwrap().push(Outgoing { id: id.to_owned(), payload: payload.to_owned() });
        Ok(())
    }
}

#[test]
fn a_host_bridge_posts_the_request_and_takes_answers_from_its_inbox() {
    let before = Drawing::new_metric();
    let after = with_point(1.0);
    let link = Recording::default();
    let bridge = HostBridge::new(link.clone());
    let inbox: Inbox = bridge.inbox();
    let mut session = Session::new(Driver::new(before.clone(), 0), bridge);

    session.submit("a1", "LINE 0,0 10,10").unwrap();
    let sent = link.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].id, "a1");
    assert_eq!(sent[0].payload, "LINE 0,0 10,10", "the host sees the payload untouched");

    inbox.push(Incoming { version: 1, changes: changes(&before, &after), request: Some("a1".into()) });
    assert_eq!(session.poll(), vec![Outcome::Event(Event::Applied { version: 1 })]);
    assert!(session.driver().outbox().is_empty());
    assert_eq!(session.driver().status(), Status::InSync);
    assert_eq!(session.driver().drawing().space(&Space::Model), after.space(&Space::Model));
}

#[test]
fn a_closed_host_link_keeps_the_outbox_and_a_reconnect_resends_it_in_order() {
    let link = Recording::closed();
    let mut session = Session::new(Driver::new(Drawing::new_metric(), 0), HostBridge::new(link.clone()));
    assert_eq!(session.submit("a1", "one"), Err(TransportError::Closed));
    assert_eq!(session.submit("a2", "two"), Err(TransportError::Closed));
    assert_eq!(session.driver().status(), Status::Offline);

    let outbox = session.driver().outbox();
    assert_eq!(outbox.len(), 2);
    assert_eq!(outbox[0], "a1");
    assert_eq!(outbox[1], "a2");

    link.reopen();
    session.reconnect(HostBridge::new(link.clone())).unwrap();
    let resent = link.sent();
    assert_eq!(resent.iter().map(|request| request.id.as_str()).collect::<Vec<_>>(), ["a1", "a2"]);
    assert_eq!(resent.iter().map(|request| request.payload.as_str()).collect::<Vec<_>>(), ["one", "two"]);
    assert_eq!(session.driver().status(), Status::Connecting, "pending until the host answers");
}

#[test]
fn a_socket_thread_link_carries_requests_and_answers_across_channels() {
    let before = Drawing::new_metric();
    let after = with_point(1.0);
    let (channel, requests, inbox) = Channel::pair();
    let mut session = Session::new(Driver::new(before.clone(), 0), channel);

    session.submit("a1", "one").unwrap();
    let sent = requests.try_recv().expect("the writer thread receives the request");
    assert_eq!(sent.id, "a1");
    assert_eq!(sent.payload, "one");

    inbox.push(Incoming { version: 1, changes: changes(&before, &after), request: Some("a1".into()) });
    assert_eq!(session.poll(), vec![Outcome::Event(Event::Applied { version: 1 })]);

    drop(requests);
    assert_eq!(session.submit("a2", "two"), Err(TransportError::Closed), "a dropped writer is a closed link");
    assert_eq!(session.driver().status(), Status::Offline);
    assert_eq!(session.driver().outbox().len(), 1);
    assert_eq!(session.driver().outbox()[0], "a2", "the request waits for a reconnect");
}
