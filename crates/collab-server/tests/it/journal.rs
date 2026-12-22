//! The durable half: the host owns the store, a restart comes back from it, and a store that
//! refuses the record refuses the command.

use std::sync::Arc;

use cadcraft_collab::apply;
use cadcraft_collab_server::{LiveRelay, RestoreError, Snapshot, changes_in_tail, changes_of};
use cadcraft_doc::{Drawing, Space};
use craft_live::{Body, DocumentId, Frame, Join, JoinRequest, Role as LiveRole, Scope, Sequence, Session as _, SessionError, SessionId};
use craft_live_relay::{Envelope, Journal, MemoryJournal};

use super::{count, points, room};

fn document() -> DocumentId {
    DocumentId::new("plan.dxf")
}

fn join(relay: &LiveRelay, display: &str, role: LiveRole) -> SessionId {
    relay.join(&document(), &JoinRequest { display: display.to_owned(), role, resume: Join::New }).expect("a fresh session joins").session
}

fn command(scope: &Scope, payload: &str) -> Body {
    Body::Command { scope: scope.clone(), payload: payload.as_bytes().to_vec() }
}

/// The drawing a peer gets from the tail alone, from version zero.
fn replica_from(relay: &LiveRelay) -> Drawing {
    let caught_up = relay
        .join(&document(), &JoinRequest { display: "observer".to_owned(), role: LiveRole::View, resume: Join::After(Sequence(0)) })
        .expect("the journal reaches zero");
    let mut drawing = Drawing::new_metric();
    apply(&mut drawing, &changes_in_tail(&caught_up.tail).expect("the tail carries change sets")).expect("the tail applies to a fresh replica");
    drawing
}

#[test]
fn an_accepted_command_reaches_the_host_store_as_its_change_set() {
    let relay = LiveRelay::new(document(), room());
    let ann = join(&relay, "ann", LiveRole::Edit);
    let scope = Scope::new("model");
    relay.acquire(&document(), &ann, &scope, 60_000).expect("the scope is free");
    assert_eq!(relay.submit(&document(), &ann, command(&scope, "1.5")), Ok(Sequence(1)));
    assert_eq!(relay.sequence(), 1, "the shared counter moved with the room's version");

    let written = relay.journal().read_all().expect("the host reads its own store");
    assert_eq!(written.len(), 1);
    let envelope = Envelope::decode(&written[0]).expect("the store holds a relay envelope");
    assert_eq!(envelope.sequence, Sequence(1));
    let kept = changes_of(&envelope.body).expect("the store holds the accepted change set, not the command");
    assert!(!kept.is_empty());

    let bob = relay
        .join(&document(), &JoinRequest { display: "bob".to_owned(), role: LiveRole::View, resume: Join::After(Sequence(0)) })
        .expect("a viewer catches up from zero");
    assert_eq!(changes_in_tail(&bob.tail).expect("the tail carries change sets"), kept, "a peer and the store see the same change set");
}

#[test]
fn a_restart_comes_back_from_the_host_store() {
    let relay = LiveRelay::new(document(), room());
    let ann = join(&relay, "ann", LiveRole::Edit);
    let scope = Scope::new("model");
    relay.acquire(&document(), &ann, &scope, 60_000).expect("the scope is free");
    relay.submit(&document(), &ann, command(&scope, "1.0")).expect("first");
    relay.submit(&document(), &ann, command(&scope, "2.0")).expect("second");
    assert_eq!(relay.version(), 2);
    let store = relay.journal();

    let checkpoint = Snapshot { version: 0, drawing: Drawing::new_metric() };
    let restarted = LiveRelay::restore(document(), checkpoint, points, store).expect("the checkpoint and the store restart the relay");
    assert_eq!(restarted.sequence(), 2, "the durable counter came back from the store");
    assert_eq!(restarted.version(), 2, "the drawing was rebuilt from the change sets");
    assert_eq!(
        replica_from(&restarted).space(&Space::Model),
        replica_from(&relay).space(&Space::Model),
        "the restarted relay holds the same drawing"
    );
    assert_eq!(count(&replica_from(&restarted)), 2);

    let caught_up = restarted
        .join(&document(), &JoinRequest { display: "bob".to_owned(), role: LiveRole::View, resume: Join::After(Sequence(0)) })
        .expect("the restored room still answers from zero");
    assert_eq!(caught_up.tail.len(), 2, "history survives the restart");

    // The next command continues the counter the restart came back with.
    let bob = join(&restarted, "bob", LiveRole::Edit);
    restarted.acquire(&document(), &bob, &scope, 60_000).expect("a fresh session takes the scope");
    assert_eq!(restarted.submit(&document(), &bob, command(&scope, "3.0")), Ok(Sequence(3)));
    assert_eq!(restarted.journal().read_all().expect("the store answers").len(), 3, "the restarted relay appends after the history it read");
}

#[test]
fn a_store_that_cannot_append_refuses_the_command_and_keeps_the_sequence() {
    /// Reports an empty store and refuses every write: a full disk.
    struct Full;

    impl Journal for Full {
        fn read_all(&self) -> Result<Vec<Vec<u8>>, String> {
            Ok(Vec::new())
        }

        fn append(&self, _entry: &[u8]) -> Result<(), String> {
            Err("the disk is full".into())
        }
    }

    let relay = LiveRelay::with_journal(document(), room(), Arc::new(Full)).expect("an empty store restarts at zero");
    let ann = join(&relay, "ann", LiveRole::Edit);
    let scope = Scope::new("model");
    relay.acquire(&document(), &ann, &scope, 60_000).expect("the scope is free");
    let refused = relay.submit(&document(), &ann, command(&scope, "1.0")).expect_err("nothing was made durable");
    assert!(matches!(refused, SessionError::Invalid(ref message) if message.contains("disk is full")), "the store's reason is reported: {refused:?}");
    assert_eq!(relay.sequence(), 0, "the durable counter did not move");
    assert!(relay.journal().read_all().expect("the store still answers").is_empty(), "nothing was written");
    assert_eq!(relay.version(), 1, "the room ran the command before the store refused it, so the host restarts from the store");
}

#[test]
fn a_store_ahead_of_the_room_is_refused_and_a_checkpoint_joins_it() {
    let store = MemoryJournal::new();
    let envelope = Envelope::new(Sequence(1), Body::Frame(Frame::new(b"[]".to_vec())));
    store.append(&envelope.encode().expect("the envelope encodes")).expect("the store takes it");
    let journal: Arc<dyn Journal> = Arc::new(store);

    let refused = LiveRelay::with_journal(document(), room(), Arc::clone(&journal)).err().expect("the room is behind the store");
    assert_eq!(refused, RestoreError::Version { journal: 1, room: 0 });

    let checkpoint = Snapshot { version: 0, drawing: Drawing::new_metric() };
    let restored = LiveRelay::restore(document(), checkpoint, points, journal).expect("the checkpoint joins the store");
    assert_eq!((restored.sequence(), restored.version()), (1, 1));
}
