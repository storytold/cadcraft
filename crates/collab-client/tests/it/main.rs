use cadcraft_collab::diff;
use cadcraft_doc::geom::Vec3;
use cadcraft_doc::{Common, Drawing, EntityKind, Point, Space};

use cadcraft_collab_client::{Driver, DriverError, Event, Status};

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
