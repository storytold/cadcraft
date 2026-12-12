//! The RFC-0020 contract over the room: a command goes through `craft_live::Session`, the relay
//! sequences it under a scope lock, and a joining peer converges from the tail it is handed.

use cadcraft_collab::apply;
use cadcraft_collab_client::TextDraft;
use cadcraft_collab_server::{LiveRelay, changes_in_tail};
use cadcraft_doc::{Drawing, Space};
use craft_live::{
    Body, DocumentId, Frame, Join, JoinRequest, Joined, PeerId, Presence as _, PresenceError, ReplicaId, Role as LiveRole, Scope, Sequence,
    Session as _, SessionError, SessionId, TextError, TextId, Texts,
};

use super::{count, room};

fn document() -> DocumentId {
    DocumentId::new("plan.dxf")
}

fn join(relay: &LiveRelay, display: &str, role: LiveRole) -> Joined {
    relay.join(&document(), &JoinRequest { display: display.to_owned(), role, resume: Join::New }).expect("a fresh session joins")
}

fn command(scope: &Scope, payload: &str) -> Body {
    Body::Command { scope: scope.clone(), payload: payload.as_bytes().to_vec() }
}

/// A replica that caught up through the contract alone: a join from zero and the tail it returns.
fn replica_from(relay: &LiveRelay) -> Drawing {
    let caught_up = relay
        .join(&document(), &JoinRequest { display: "observer".to_owned(), role: LiveRole::View, resume: Join::After(Sequence(0)) })
        .expect("the journal reaches zero");
    let mut drawing = Drawing::new_metric();
    apply(&mut drawing, &changes_in_tail(&caught_up.tail).expect("the tail carries change sets")).expect("the tail applies to a fresh replica");
    drawing
}

#[test]
fn a_command_through_the_contract_converges_at_a_peer() {
    let relay = LiveRelay::new(document(), room());
    let ann = join(&relay, "ann", LiveRole::Edit);
    assert!(!ann.resumed);
    assert!(ann.tail.is_empty(), "an empty journal hands a new peer no tail");
    assert_eq!(ann.sequence, Sequence(0));

    let scope = Scope::new("model");
    relay.acquire(&document(), &ann.session, &scope, 60_000).expect("the scope is free");
    assert_eq!(relay.submit(&document(), &ann.session, command(&scope, "1.5")), Ok(Sequence(1)));
    assert_eq!(relay.version(), 1);

    let bob = join(&relay, "bob", LiveRole::Edit);
    assert_eq!(bob.sequence, Sequence(1));
    assert_eq!(bob.tail.len(), 1, "one committed version, one frame");
    let mut bob_replica = Drawing::new_metric();
    apply(&mut bob_replica, &changes_in_tail(&bob.tail).expect("the tail carries change sets")).expect("the tail applies to a fresh replica");
    assert_eq!(count(&bob_replica), 1);
    assert_eq!(replica_from(&relay).space(&Space::Model), bob_replica.space(&Space::Model), "both peers converge on the relay's drawing");

    let caught_up = relay
        .join(&document(), &JoinRequest { display: "bob".to_owned(), role: LiveRole::Edit, resume: Join::After(Sequence(1)) })
        .expect("a replica at the head catches up with nothing");
    assert!(caught_up.tail.is_empty());
    assert_eq!(caught_up.sequence, Sequence(1));
    let ahead = relay.join(&document(), &JoinRequest { display: "bob".to_owned(), role: LiveRole::Edit, resume: Join::After(Sequence(2)) });
    assert_eq!(ahead.expect_err("a sequence ahead of the relay is refused"), SessionError::SequenceAhead);
}

#[test]
fn a_command_needs_its_scope_lock_and_a_viewer_cannot_write() {
    let relay = LiveRelay::new(document(), room());
    let ann = join(&relay, "ann", LiveRole::Edit);
    let bob = join(&relay, "bob", LiveRole::Comment);
    let scope = Scope::new("model");

    assert_eq!(relay.submit(&document(), &ann.session, command(&scope, "1.0")), Err(SessionError::LockRequired(scope.clone())));
    let lock = relay.acquire(&document(), &ann.session, &scope, 1_000).expect("the scope is free");
    assert_eq!(lock.expires_in_ms, 1_000);
    let holder = PeerId::new(ann.session.as_str());
    assert_eq!(relay.acquire(&document(), &bob.session, &scope, 1_000), Err(SessionError::Locked { scope: scope.clone(), holder: holder.clone() }));
    assert_eq!(relay.refresh(&document(), &bob.session, &scope, 1_000), Err(SessionError::Locked { scope: scope.clone(), holder: holder.clone() }));
    assert_eq!(relay.release(&document(), &bob.session, &scope), Err(SessionError::Locked { scope: scope.clone(), holder }));

    assert_eq!(
        relay.submit(&document(), &bob.session, command(&scope, "1.0")),
        Err(SessionError::ReadOnly),
        "a commenter is a viewer in the cabinet and may not run a command"
    );
    assert_eq!(relay.submit(&document(), &ann.session, command(&scope, "1.0")), Ok(Sequence(1)));

    relay.release(&document(), &ann.session, &scope).expect("the holder releases");
    relay.acquire(&document(), &bob.session, &scope, 1_000).expect("a viewer may hold a scope");
    assert_eq!(
        relay.refresh(&document(), &ann.session, &scope, 1_000),
        Err(SessionError::Locked { scope: scope.clone(), holder: PeerId::new(bob.session.as_str()) })
    );
}

#[test]
fn locks_expire_on_the_relay_clock_and_a_resume_keeps_what_is_left() {
    let relay = LiveRelay::new(document(), room());
    let ann = join(&relay, "ann", LiveRole::Edit);
    let bob = join(&relay, "bob", LiveRole::Edit);
    let scope = Scope::new("model");
    relay.acquire(&document(), &ann.session, &scope, 1_000).expect("taken");
    relay.advance_ms(999);
    assert_eq!(
        relay.acquire(&document(), &bob.session, &scope, 500),
        Err(SessionError::Locked { scope: scope.clone(), holder: PeerId::new(ann.session.as_str()) })
    );
    relay.advance_ms(1);
    relay.acquire(&document(), &bob.session, &scope, 1_000).expect("the lock's time to live passed");

    assert_eq!(relay.submit(&document(), &bob.session, command(&scope, "2.0")), Ok(Sequence(1)));
    let sheet = Scope::new("sheet");
    relay.acquire(&document(), &ann.session, &sheet, 1_000).expect("ann takes another scope");
    assert_eq!(relay.submit(&document(), &ann.session, command(&sheet, "3.0")), Ok(Sequence(2)));
    assert_eq!(relay.submit(&document(), &bob.session, command(&scope, "4.0")), Ok(Sequence(3)), "ann misses this one");

    relay.advance_ms(250);
    let resumed = relay
        .join(&document(), &JoinRequest { display: "ann".to_owned(), role: LiveRole::Edit, resume: Join::Session(ann.session.clone()) })
        .expect("the session resumes");
    assert!(resumed.resumed);
    assert_eq!((resumed.session.clone(), resumed.replica), (ann.session.clone(), ann.replica));
    assert_eq!(
        resumed.tail.len(),
        3,
        "every version since the last tail handed out, the peer's own submissions included: a contract client has not applied them yet"
    );
    let mut caught_up = Drawing::new_metric();
    apply(&mut caught_up, &changes_in_tail(&resumed.tail).expect("the tail carries change sets")).expect("the resume tail applies");
    assert_eq!(count(&caught_up), 3, "the resume tail catches the replica up to the relay");
    assert_eq!(resumed.locks.len(), 1, "only the lock this session still holds");
    assert_eq!(resumed.locks[0].expires_in_ms, 750);
    let again = relay
        .join(&document(), &JoinRequest { display: "ann".to_owned(), role: LiveRole::Edit, resume: Join::Session(ann.session.clone()) })
        .expect("the same session resumes again");
    assert!(again.tail.is_empty(), "the tail handed out is the peer's state, not a replay");
    let ghost = SessionId::new("ghost");
    let unknown = relay.join(&document(), &JoinRequest { display: "ghost".to_owned(), role: LiveRole::Edit, resume: Join::Session(ghost) });
    assert_eq!(unknown.expect_err("nobody to resume"), SessionError::UnknownSession);
}

#[test]
fn presence_is_latest_wins_and_a_leave_drops_the_window() {
    let relay = LiveRelay::new(document(), room());
    let ann = join(&relay, "ann", LiveRole::Edit);
    let bob = join(&relay, "bob", LiveRole::Comment);
    relay.publish(&document(), &ann.session, "cursor", vec![1, 2]).expect("a cursor");
    relay.publish(&document(), &bob.session, "cursor", vec![3]).expect("a viewer may publish presence");
    relay.publish(&document(), &bob.session, "cursor", vec![4, 5]).expect("latest wins");

    let seen = relay.snapshot(&document()).expect("a presence snapshot");
    assert_eq!(seen.len(), 2);
    let bob_seen = seen.iter().find(|entry| entry.peer.display == "bob").expect("bob is present");
    assert_eq!(bob_seen.payload, vec![4, 5]);
    assert_eq!(bob_seen.peer.role, LiveRole::Comment, "the contract role crosses unchanged; the cabinet narrows it on its own side");

    craft_live::Session::leave(&relay, &document(), &bob.session).expect("bob leaves");
    let after = relay.snapshot(&document()).expect("a snapshot after the leave");
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].peer.display, "ann");

    craft_live::Presence::leave(&relay, &document(), &ann.session).expect("presence leaves without the session");
    assert!(relay.snapshot(&document()).expect("a snapshot after a presence leave").is_empty());

    assert_eq!(relay.publish(&document(), &bob.session, "cursor", vec![9]), Err(PresenceError::UnknownSession));
    let other = DocumentId::new("other.dxf");
    assert_eq!(relay.publish(&other, &ann.session, "cursor", vec![9]), Err(PresenceError::Absent));
    assert_eq!(relay.snapshot(&other).expect_err("another document has no relay"), PresenceError::Absent);
}

#[test]
fn a_session_that_left_or_never_joined_is_unknown_and_moves_no_version() {
    let relay = LiveRelay::new(document(), room());
    let scope = Scope::new("model");
    let ghost = SessionId::new("ghost");
    assert_eq!(relay.submit(&document(), &ghost, command(&scope, "1.0")), Err(SessionError::UnknownSession));

    let ann = join(&relay, "ann", LiveRole::Edit);
    relay.acquire(&document(), &ann.session, &scope, 1_000).expect("the scope is free");
    assert_eq!(
        relay.submit(&document(), &ann.session, Body::Crdt { kind: "text".to_owned(), payload: vec![1] }),
        Err(SessionError::Invalid("the text surface is its own contract (`Texts`); a crdt body carries no text operation here".to_owned())),
        "text is a contract surface, not a sequenced body"
    );
    assert!(matches!(relay.submit(&document(), &ann.session, Body::Frame(Frame::new(vec![1]))), Err(SessionError::Invalid(_))));

    craft_live::Session::leave(&relay, &document(), &ann.session).expect("ann leaves");
    assert_eq!(relay.submit(&document(), &ann.session, command(&scope, "1.0")), Err(SessionError::UnknownSession));
    assert_eq!(relay.version(), 0, "a refused body and a leave move no version");
}

/// The lock-free text surface: a text is created before it is used, operations merge in any order
/// and on a repeat, and none of it moves the room's version.
#[test]
fn a_text_converges_over_the_contract_without_moving_a_version() {
    let relay = LiveRelay::new(document(), room());
    let _ann = join(&relay, "ann", LiveRole::Edit);
    let text = TextId::new("cadcraft:mtext/2A");
    assert_eq!(relay.text(&document(), &text), Err(TextError::Unknown), "a text is created before it is read");

    relay.create(&document(), &text).expect("the text is created");
    let mut draft = TextDraft::new(text.clone(), ReplicaId(1));
    let ops = draft.append("hello");
    for op in &ops {
        relay.apply(&document(), &text, op).expect("the op merges");
    }
    assert_eq!(relay.text(&document(), &text).expect("the text reads"), "hello");
    assert_eq!(relay.version(), 0, "a text moves no version");

    // A second session applies the same operations again; the engine de-duplicates by element id.
    let _bob = join(&relay, "bob", LiveRole::Edit);
    for op in &ops {
        relay.apply(&document(), &text, op).expect("a repeat is accepted");
    }
    assert_eq!(relay.text(&document(), &text).expect("the text reads"), "hello", "a repeat does not duplicate");
    assert_eq!(relay.version(), 0);
}

/// A text is bound to the relay's document: another document is `Unknown`, and an operation on a
/// text nobody created is refused instead of inventing one.
#[test]
fn a_text_is_scoped_to_its_document_and_created_first() {
    let relay = LiveRelay::new(document(), room());
    let _ann = join(&relay, "ann", LiveRole::Edit);
    let text = TextId::new("cadcraft:attrib/41/PART_NO");
    let op = TextDraft::new(text.clone(), ReplicaId(1)).append("x").remove(0);
    assert_eq!(relay.apply(&document(), &text, &op), Err(TextError::Unknown), "an apply needs a created text");

    let other = DocumentId::new("other.dxf");
    assert_eq!(relay.create(&other, &text), Err(TextError::Unknown));
    assert_eq!(relay.text(&other, &text), Err(TextError::Unknown));

    relay.create(&document(), &text).expect("the text is created");
    relay.apply(&document(), &text, &op).expect("the created text takes the op");
    assert_eq!(relay.text(&document(), &text).expect("the attribute text reads"), "x");
}

/// Only an editor writes text: the contract carries no session, so the transport asks the relay
/// for the writer before it calls the surface, and a viewer or a comment is refused there.
#[test]
fn only_an_editor_is_a_text_writer() {
    let relay = LiveRelay::new(document(), room());
    let ann = join(&relay, "ann", LiveRole::Edit);
    let commenter = join(&relay, "carl", LiveRole::Comment);
    let viewer = join(&relay, "vic", LiveRole::View);
    assert_eq!(relay.text_writer(&document(), &ann.session), Ok(()));
    assert_eq!(relay.text_writer(&document(), &commenter.session), Err(TextError::Invalid), "a comment may not change the drawing");
    assert_eq!(relay.text_writer(&document(), &viewer.session), Err(TextError::Invalid));
    assert_eq!(relay.text_writer(&document(), &SessionId::new("ghost")), Err(TextError::Absent));
    assert_eq!(relay.text_writer(&DocumentId::new("other.dxf"), &ann.session), Err(TextError::Unknown));
}
