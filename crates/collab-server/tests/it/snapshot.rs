//! Compaction: a snapshot beside a truncated journal. A join from the snapshot and the tail
//! reaches the same drawing as the full journal, a restart keeps the version, and the retention
//! ceilings make the host compact on its own beat.

use std::path::PathBuf;
use std::sync::Arc;

use cadcraft_collab::apply;
use cadcraft_collab_server::{Counters, FileJournal, LiveRelay, Retention, STORE_MAGIC, Snapshot, StoredSnapshot, changes_in_tail, retain};
use cadcraft_doc::{Drawing, Space};
use craft_live::{Body, DocumentId, Join, JoinRequest, Role as LiveRole, Scope, Sequence, Session as _, SessionId};

use super::{count, points, room};

fn document() -> DocumentId {
    DocumentId::new("plan.dxf")
}

fn path(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("cadcraft-snapshot-{}-{name}", std::process::id()));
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

/// The drawing a peer gets from the tail alone, from version zero.
fn replica_from(relay: &LiveRelay) -> Drawing {
    let caught_up = relay
        .join(&document(), &JoinRequest { display: "observer".to_owned(), role: LiveRole::View, resume: Join::After(Sequence(0)) })
        .expect("the journal reaches zero");
    let mut drawing = Drawing::new_metric();
    apply(&mut drawing, &changes_in_tail(&caught_up.tail).expect("the tail carries change sets")).expect("the tail applies to a fresh replica");
    drawing
}

fn snapshot_bytes(drawing: &Drawing) -> Vec<u8> {
    cadcraft_io::write_dxf(drawing).into_bytes()
}

fn decode(bytes: &[u8]) -> Drawing {
    cadcraft_io::read_dxf(bytes).expect("the snapshot is a drawing")
}

/// Command `payload` on the one scope, as an editor.
fn submit(relay: &LiveRelay, session: &SessionId, scope: &Scope, payload: &str) -> Sequence {
    relay.submit(&document(), session, command(scope, payload)).expect("the command commits")
}

#[test]
fn a_join_by_snapshot_and_tail_converges_with_the_full_journal() {
    let store = Arc::new(FileJournal::open(path("join")).expect("a fresh store opens"));
    let relay = LiveRelay::with_journal(document(), room(), store.clone()).expect("an empty store restarts at zero");
    let ann = join(&relay, "ann", LiveRole::Edit);
    let scope = Scope::new("model");
    relay.acquire(&document(), &ann, &scope, 60_000).expect("the scope is free");
    for payload in ["1.0", "2.0", "3.0", "4.0", "5.0"] {
        submit(&relay, &ann, &scope, payload);
    }

    let checkpoint = relay.checkpoint();
    assert_eq!((checkpoint.version, checkpoint.sequence), (5, 5), "the snapshot names the drawing, its version and the journal's head");
    let bytes = snapshot_bytes(&checkpoint.drawing);
    store.write_snapshot(&StoredSnapshot { version: 5, sequence: 5, bytes: bytes.clone() }).expect("the snapshot lands");
    let compacted = store.compact(5).expect("the journal is truncated to the snapshot");
    assert_eq!((compacted.dropped, compacted.kept), (5, 0), "the snapshot covers every committed version");

    // Commands after the snapshot are the tail the pair keeps.
    submit(&relay, &ann, &scope, "6.0");
    submit(&relay, &ann, &scope, "7.0");
    let expected = replica_from(&relay);
    assert_eq!(count(&expected), 7);

    let restarted = LiveRelay::restore(document(), Snapshot { version: 5, drawing: decode(&bytes) }, points, store.clone())
        .expect("the snapshot and the tail restart the relay");
    assert_eq!((restarted.version(), restarted.sequence()), (7, 7), "the tail after the snapshot is applied, not rerun");
    let (snapshot, joined) = restarted
        .join_with_snapshot(&document(), &JoinRequest { display: "new".to_owned(), role: LiveRole::View, resume: Join::After(Sequence(0)) })
        .expect("a peer behind the floor joins with a snapshot");
    let snapshot = snapshot.expect("the journal no longer reaches zero, so a snapshot is handed out");
    assert_eq!(snapshot.version, 5);
    assert_eq!(joined.tail.len(), 2, "the tail after the snapshot, not the whole journal");
    let mut replica = snapshot.drawing;
    apply(&mut replica, &changes_in_tail(&joined.tail).expect("the tail carries change sets")).expect("the tail applies to the snapshot");
    assert_eq!(replica.space(&Space::Model), expected.space(&Space::Model), "snapshot plus tail equals the full journal");
    assert_eq!(count(&replica), 7);
}

#[test]
fn compaction_keeps_the_commands_after_the_snapshot_and_loses_none() {
    let store = Arc::new(FileJournal::open(path("keep")).expect("a fresh store opens"));
    let relay = LiveRelay::with_journal(document(), room(), store.clone()).expect("an empty store restarts at zero");
    let ann = join(&relay, "ann", LiveRole::Edit);
    let scope = Scope::new("model");
    relay.acquire(&document(), &ann, &scope, 60_000).expect("the scope is free");
    for payload in ["1.0", "2.0", "3.0", "4.0", "5.0"] {
        submit(&relay, &ann, &scope, payload);
    }
    let expected = replica_from(&relay);

    // A checkpoint at version three, built from the first three committed change sets.
    let full = relay
        .join(&document(), &JoinRequest { display: "builder".to_owned(), role: LiveRole::View, resume: Join::After(Sequence(0)) })
        .expect("the journal reaches zero");
    let mut at_three = Drawing::new_metric();
    apply(&mut at_three, &changes_in_tail(&full.tail[..3]).expect("three change sets")).expect("they apply to a fresh replica");
    store.write_snapshot(&StoredSnapshot { version: 3, sequence: 3, bytes: snapshot_bytes(&at_three) }).expect("the snapshot lands");
    let compacted = store.compact(3).expect("the journal is truncated at the snapshot");
    assert_eq!((compacted.dropped, compacted.kept), (3, 2), "the commits after the snapshot stay");

    let restarted =
        LiveRelay::restore(document(), Snapshot { version: 3, drawing: at_three }, points, store.clone()).expect("the pair restarts the relay");
    assert_eq!((restarted.version(), restarted.sequence()), (5, 5), "no accepted command was lost");
    assert_eq!(restarted.checkpoint().drawing, expected, "the snapshot and the two kept frames rebuild the same drawing");
    assert_eq!(count(&expected), 5);

    let bob = restarted
        .join(&document(), &JoinRequest { display: "bob".to_owned(), role: LiveRole::Edit, resume: Join::After(Sequence(5)) })
        .expect("a peer at the head joins without a snapshot")
        .session;
    restarted.acquire(&document(), &bob, &scope, 60_000).expect("a fresh session takes the scope");
    assert_eq!(restarted.submit(&document(), &bob, command(&scope, "6.0")), Ok(Sequence(6)), "the counter continues after the snapshot");
    assert_eq!(store.read().expect("the store validates").len(), 3, "the reopened tail takes the next record");
}

#[test]
fn a_restart_from_a_retention_compacted_store_keeps_the_version() {
    let counters = Counters::shared();
    let store = Arc::new(FileJournal::open_metered(path("retention"), Arc::clone(&counters)).expect("a metered store opens"));
    let relay = LiveRelay::with_journal(document(), room(), store.clone()).expect("an empty store restarts at zero");
    let ann = join(&relay, "ann", LiveRole::Edit);
    let scope = Scope::new("model");
    relay.acquire(&document(), &ann, &scope, 60_000).expect("the scope is free");
    for payload in ["1.0", "2.0", "3.0", "4.0", "5.0"] {
        submit(&relay, &ann, &scope, payload);
    }
    let expected = replica_from(&relay);
    let retention = Retention::new(u64::MAX, 3);
    assert!(store.exceeds(retention), "five versions are over a time to live of three");

    let compacted = retain(&relay, &store, retention, snapshot_bytes).expect("the policy compacts").expect("the ceiling was exceeded");
    assert!(compacted.dropped >= 2, "the oldest versions left the journal");
    assert!(!store.exceeds(retention), "a compacted journal is within the ceiling");
    assert_eq!(retain(&relay, &store, retention, snapshot_bytes).expect("a second pass reads the store"), None, "nothing to do twice");
    let metrics = counters.snapshot();
    assert_eq!(metrics.compactions, 1, "one compaction run is published");
    assert_eq!(metrics.journal_versions, 0, "the snapshot covers every version the journal held");
    assert_eq!(metrics.journal_bytes, STORE_MAGIC.len() as u64, "only the journal header stays");

    let stored = store.read_snapshot().expect("the snapshot reads back").expect("the host wrote one");
    assert_eq!((stored.version, stored.sequence), (5, 5));
    let restarted = LiveRelay::restore(document(), Snapshot { version: stored.version, drawing: decode(&stored.bytes) }, points, store.clone())
        .expect("the snapshot alone restarts the relay");
    assert_eq!((restarted.version(), restarted.sequence()), (5, 5));
    assert_eq!(restarted.checkpoint().drawing.space(&Space::Model), expected.space(&Space::Model), "the version came back with its drawing");
}

#[test]
fn the_size_limit_triggers_a_compaction() {
    let counters = Counters::shared();
    let store = Arc::new(FileJournal::open_metered(path("bytes"), Arc::clone(&counters)).expect("a metered store opens"));
    let relay = LiveRelay::with_journal(document(), room(), store.clone()).expect("an empty store restarts at zero");
    let ann = join(&relay, "ann", LiveRole::Edit);
    let scope = Scope::new("model");
    relay.acquire(&document(), &ann, &scope, 60_000).expect("the scope is free");
    let retention = Retention::new(1_024, u64::MAX);
    let mut submitted = 1u64;
    submit(&relay, &ann, &scope, "1.0");
    while !store.exceeds(retention) && submitted < 200 {
        submitted += 1;
        submit(&relay, &ann, &scope, &format!("{submitted}.0"));
    }
    assert!(store.exceeds(retention), "the journal outgrew its byte ceiling");
    let expected = replica_from(&relay);
    let before = store.len();
    let compacted = retain(&relay, &store, retention, snapshot_bytes).expect("the policy compacts").expect("the byte ceiling was exceeded");
    assert!(compacted.dropped >= 1);
    assert!(compacted.bytes < before, "the rewritten journal is smaller than the one that crossed the line");
    assert!(!store.exceeds(retention), "the rewritten journal is within the ceiling");
    assert_eq!(counters.snapshot().compactions, 1);
    assert_eq!(counters.snapshot().journal_bytes, compacted.bytes);

    let stored = store.read_snapshot().expect("the snapshot reads back").expect("the host wrote one");
    let restarted = LiveRelay::restore(document(), Snapshot { version: stored.version, drawing: decode(&stored.bytes) }, points, store.clone())
        .expect("the snapshot restarts the relay");
    assert_eq!((restarted.version(), restarted.sequence()), (submitted, submitted));
    assert_eq!(
        restarted.checkpoint().drawing.space(&Space::Model),
        expected.space(&Space::Model),
        "the size-triggered snapshot holds the same drawing"
    );
}
