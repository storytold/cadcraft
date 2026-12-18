//! What `/metrics` publishes: two clients are seen, a command is accepted or refused, a frame over
//! the limit never reaches the room, and the host's store refusal is counted by its kind.

use std::path::PathBuf;
use std::sync::Arc;

use cadcraft_collab_server::{Counters, FileJournal, LiveRelay, MAX_FRAME_BYTES, STORE_MAGIC};
use craft_live::{Body, DocumentId, Join, JoinRequest, Role as LiveRole, Scope, Session as _, SessionId};

use super::room;

fn document() -> DocumentId {
    DocumentId::new("plan.dxf")
}

fn path(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("cadcraft-metrics-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("the temporary directory is created");
    directory.join("journal.bin")
}

fn join(relay: &LiveRelay, display: &str, role: LiveRole) -> SessionId {
    relay.join(&document(), &JoinRequest { display: display.to_owned(), role, resume: Join::New }).expect("a fresh session joins").session
}

fn command(scope: &Scope, payload: &str) -> Body {
    Body::Command { scope: scope.clone(), payload: payload.as_bytes().to_vec() }
}

#[test]
fn two_clients_are_present_and_their_commands_are_counted() {
    let counters = Counters::shared();
    let relay = LiveRelay::new(document(), room()).metered(Arc::clone(&counters));
    let ann = join(&relay, "ann", LiveRole::Edit);
    let bob = join(&relay, "bob", LiveRole::View);
    assert_eq!(counters.snapshot().sessions, 2, "both joins are present, a resume is not a second one");

    let scope = Scope::new("model");
    relay.acquire(&document(), &ann, &scope, 60_000).expect("the scope is free");
    relay.submit(&document(), &ann, command(&scope, "1.0")).expect("an editor writes");
    relay.submit(&document(), &bob, command(&scope, "2.0")).expect_err("a viewer may not write");

    let metrics = counters.snapshot();
    assert_eq!(metrics.commands_accepted, 1);
    assert_eq!(metrics.commands_refused, 1, "the viewer's command is refused once");
    assert_eq!(metrics.frames_refused, 0);

    let text = metrics.render();
    assert!(text.contains("cadcraft_relay_commands_accepted_total 1"), "{text}");
    assert!(text.contains("cadcraft_relay_sessions 2"), "{text}");
    assert!(!text.contains("1.0"), "no command payload reaches the scrape");

    relay.leave(&document(), &ann).expect("the session leaves");
    assert_eq!(counters.snapshot().sessions, 1, "a leaving session is no longer present");
}

#[test]
fn a_frame_above_the_limit_is_refused_before_the_room_sees_it() {
    let counters = Counters::shared();
    let relay = LiveRelay::new(document(), room()).metered(Arc::clone(&counters));
    let ann = join(&relay, "ann", LiveRole::Edit);
    let scope = Scope::new("model");
    relay.acquire(&document(), &ann, &scope, 60_000).expect("the scope is free");

    let payload = vec![b'0'; MAX_FRAME_BYTES + 1];
    let refusal = relay.submit(&document(), &ann, Body::Command { scope: scope.clone(), payload }).expect_err("a frame above the limit is refused");
    assert!(format!("{refusal}").contains("above the"), "{refusal:?}");

    let metrics = counters.snapshot();
    assert_eq!(metrics.frames_refused, 1);
    assert_eq!(metrics.commands_refused, 1);
    assert_eq!(metrics.commands_accepted, 0);
    assert_eq!(relay.version(), 0, "the room never ran the oversize command");
}

#[test]
fn a_store_refusal_is_counted_by_its_kind_and_the_bytes_are_visible() {
    let counters = Counters::shared();
    let store = FileJournal::open_metered(path("bytes"), Arc::clone(&counters)).expect("an empty file opens");
    store.append(b"first").expect("the store takes a record");
    let on_disk = std::fs::metadata(store.path()).expect("the file exists").len();
    assert_eq!(counters.snapshot().journal_bytes, on_disk, "the scrape reports the durable length");

    // An outsider shortens the file: the next read is refused as a change, not replayed.
    std::fs::OpenOptions::new().write(true).open(store.path()).expect("the file opens").set_len(on_disk - 1).expect("the file shrinks");
    assert!(store.read().is_err(), "a changed file is not trusted");
    assert_eq!(counters.snapshot().store_changed, 1);

    let torn = path("torn");
    let mut bytes = STORE_MAGIC.to_vec();
    bytes.extend_from_slice(&4u32.to_le_bytes());
    bytes.extend_from_slice(b"ab");
    std::fs::write(&torn, bytes).expect("a torn store exists");
    assert!(FileJournal::open_metered(&torn, Arc::clone(&counters)).is_err(), "a torn tail refuses the open");
    assert_eq!(counters.snapshot().store_torn_tail, 1);
    assert_eq!(counters.snapshot().store_changed, 1, "the kinds are counted apart");
}
