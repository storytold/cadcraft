//! The durable store a host reopens: an append-only file of relay envelopes. A torn tail or a
//! foreign write is refused, the sequence does not move, and a restart continues the history.

use std::path::PathBuf;
use std::sync::Arc;

use cadcraft_collab::apply;
use cadcraft_collab_server::{FileJournal, LiveRelay, STORE_MAGIC, Snapshot, StoreError, changes_in_tail};
use cadcraft_doc::{Drawing, Space};
use craft_live::{Body, DocumentId, Join, JoinRequest, Role as LiveRole, Scope, Sequence, Session as _, SessionError, SessionId};

use super::{count, points, room};

fn document() -> DocumentId {
    DocumentId::new("plan.dxf")
}

fn path(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("cadcraft-store-{}-{name}", std::process::id()));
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

/// One record exactly as the store writes it: a little-endian length, then the bytes.
fn framed(bytes: &[u8]) -> Vec<u8> {
    let mut record = (bytes.len() as u32).to_le_bytes().to_vec();
    record.extend_from_slice(bytes);
    record
}

#[test]
fn an_empty_file_opens_as_an_empty_store_and_takes_the_first_record() {
    let path = path("empty");
    std::fs::write(&path, []).expect("an empty file exists");

    let store = FileJournal::open(&path).expect("an empty file is an empty store");
    assert_eq!(store.entries(), 0);
    assert!(store.read().expect("the empty store reads back").is_empty());
    assert_eq!(std::fs::metadata(&path).expect("the file exists").len(), STORE_MAGIC.len() as u64, "the header is written");

    store.append(b"first").expect("the store takes a record");
    assert_eq!(store.entries(), 1);
    assert_eq!(store.read().expect("the record reads back"), vec![b"first".to_vec()]);

    let reopened = FileJournal::open(&path).expect("the same file opens again");
    assert_eq!(reopened.entries(), 1);
    assert_eq!(reopened.read().expect("the history survives the reopen"), vec![b"first".to_vec()]);
}

#[test]
fn a_reopened_store_continues_after_the_records_it_validated() {
    let path = path("reopen");
    let store = FileJournal::open(&path).expect("a missing file is created");
    store.append(b"one").expect("first");
    store.append(b"two").expect("second");
    drop(store);

    let reopened = FileJournal::open(&path).expect("the file validates");
    assert_eq!(reopened.entries(), 2);
    reopened.append(b"three").expect("a reopened store appends after its history");
    drop(reopened);

    let again = FileJournal::open(&path).expect("the file validates again");
    let records = again.read().expect("all records read back");
    assert_eq!(records, vec![b"one".to_vec(), b"two".to_vec(), b"three".to_vec()]);
}

#[test]
fn a_torn_tail_is_refused_at_open() {
    let path = path("torn");
    let mut bytes = STORE_MAGIC.to_vec();
    bytes.extend_from_slice(&framed(b"first"));
    // A length field that promises five bytes but leaves only one: the write was interrupted.
    bytes.extend_from_slice(&[5, 0, 0, 0, b'o']);
    std::fs::write(&path, &bytes).expect("the torn file exists");

    let refused = FileJournal::open(&path).expect_err("a torn tail is not a store");
    match &refused {
        StoreError::TornTail { offset, kept, .. } => {
            assert_eq!(*offset, (STORE_MAGIC.len() + framed(b"first").len()) as u64);
            assert_eq!(*kept, 1);
        }
        other => panic!("a torn tail must be refused as torn: {other}"),
    }
    assert!(refused.to_string().contains("torn"), "the refusal names the torn record: {refused}");

    // The complete prefix still validates on its own; only the tail is lost.
    std::fs::write(&path, &bytes[..STORE_MAGIC.len() + framed(b"first").len()]).expect("the prefix is written back");
    let store = FileJournal::open(&path).expect("the complete prefix is a store");
    assert_eq!(store.read().expect("the prefix reads back"), vec![b"first".to_vec()]);
}

#[test]
fn a_file_that_is_not_the_store_is_refused() {
    let path = path("corrupt");
    std::fs::write(&path, b"NOTSTORE and then some").expect("a foreign file exists");
    assert!(matches!(FileJournal::open(&path), Err(StoreError::Header { .. })));

    std::fs::write(&path, b"CADC").expect("a truncated header exists");
    assert!(matches!(FileJournal::open(&path), Err(StoreError::Header { .. })));

    let mut bytes = STORE_MAGIC.to_vec();
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    std::fs::write(&path, &bytes).expect("a zero-length record exists");
    assert!(matches!(FileJournal::open(&path), Err(StoreError::Record { length: 0, .. })), "a zero length is corrupt");

    let mut bytes = STORE_MAGIC.to_vec();
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    std::fs::write(&path, &bytes).expect("an impossible length exists");
    match FileJournal::open(&path) {
        Err(StoreError::Record { length, .. }) => assert_eq!(length, u64::from(u32::MAX)),
        other => panic!("an impossible length must be refused: {other:?}"),
    }
}

#[test]
fn a_torn_tail_after_open_is_refused_and_the_sequence_stays() {
    let path = path("torn-after-open");
    let store = Arc::new(FileJournal::open(&path).expect("a fresh store opens"));
    let relay = LiveRelay::with_journal(document(), room(), store.clone()).expect("an empty store restarts at zero");
    let ann = join(&relay, "ann", LiveRole::Edit);
    let scope = Scope::new("model");
    relay.acquire(&document(), &ann, &scope, 60_000).expect("the scope is free");
    relay.submit(&document(), &ann, command(&scope, "1.0")).expect("the first command is durable");
    assert_eq!((relay.sequence(), relay.version(), store.entries()), (1, 1, 1));

    // An interrupted writer leaves a torn record after the valid history.
    let mut torn = std::fs::read(&path).expect("the store file exists");
    torn.extend_from_slice(&[9, 0, 0, 0, b'h']);
    std::fs::write(&path, &torn).expect("the torn record lands");

    let refused = relay.submit(&document(), &ann, command(&scope, "2.0")).expect_err("the store cannot take the record");
    assert!(matches!(refused, SessionError::Invalid(_)), "the store's reason is reported: {refused:?}");
    assert_eq!(relay.sequence(), 1, "the durable counter did not move");
    assert_eq!(relay.version(), 2, "the room ran the command; the host restarts from the store it can still read");
    assert!(matches!(store.read(), Err(StoreError::Changed { .. })), "the store refuses a file it did not validate");
}

#[test]
fn a_relay_restarts_from_the_file_and_the_sequence_continues() {
    let path = path("restart");
    let store = Arc::new(FileJournal::open(&path).expect("a fresh store opens"));
    let relay = LiveRelay::with_journal(document(), room(), store.clone()).expect("an empty store restarts at zero");
    let ann = join(&relay, "ann", LiveRole::Edit);
    let scope = Scope::new("model");
    relay.acquire(&document(), &ann, &scope, 60_000).expect("the scope is free");
    relay.submit(&document(), &ann, command(&scope, "1.0")).expect("first");
    relay.submit(&document(), &ann, command(&scope, "2.0")).expect("second");
    assert_eq!((relay.sequence(), relay.version()), (2, 2));
    let before = replay_drawing(&relay);
    drop(relay);
    drop(store);

    let reopened = Arc::new(FileJournal::open(&path).expect("the host reopens its store"));
    let checkpoint = Snapshot { version: 0, drawing: Drawing::new_metric() };
    let restarted = LiveRelay::restore(document(), checkpoint, points, reopened.clone()).expect("the file restarts the relay");
    assert_eq!(restarted.sequence(), 2, "the durable counter came back from the file");
    assert_eq!(restarted.version(), 2, "the change sets rebuilt the drawing");
    assert_eq!(replay_drawing(&restarted), before, "the restarted relay holds the same drawing");
    assert_eq!(count(&before), 2);

    let bob = join(&restarted, "bob", LiveRole::Edit);
    restarted.acquire(&document(), &bob, &scope, 60_000).expect("a fresh session takes the scope");
    assert_eq!(restarted.submit(&document(), &bob, command(&scope, "3.0")), Ok(Sequence(3)));
    assert_eq!(reopened.entries(), 3, "the reopened store appended after the history it read");
    assert_eq!(reopened.read().expect("the whole file validates").len(), 3);
}

/// The drawing a peer gets from the tail alone, from version zero.
fn replay_drawing(relay: &LiveRelay) -> Drawing {
    let caught_up = relay
        .join(&document(), &JoinRequest { display: "observer".to_owned(), role: LiveRole::View, resume: Join::After(Sequence(0)) })
        .expect("the journal reaches zero");
    let mut drawing = Drawing::new_metric();
    apply(&mut drawing, &changes_in_tail(&caught_up.tail).expect("the tail carries change sets")).expect("the tail applies to a fresh replica");
    assert!(drawing.space(&Space::Model).is_some());
    drawing
}
