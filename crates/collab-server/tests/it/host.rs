//! The WebSocket host end to end: a native socket client joins the relay, publishes a change set,
//! a second peer catches up through the tail, and a viewer is refused by the role the host stamped
//! from its token. This is the network path a browser page takes.

use std::sync::Arc;

use cadcraft_collab::{Change, diff};
use cadcraft_collab_client::{Auth, LiveClient, LiveSocket, Token};
use cadcraft_collab_server::host;
use cadcraft_collab_server::{FileJournal, LiveRelay, Room, Snapshot, compact};
use cadcraft_doc::geom::Vec3;
use cadcraft_doc::{Common, Drawing, EntityKind, Point, Space};
use craft_live::{Body, DocumentId, Join, JoinRequest, Presence as _, Role, Scope, Session as _, SessionError};

fn document() -> DocumentId {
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

/// The room's command layer: the payload is the change set the window published.
fn executor(drawing: &mut Drawing, payload: &str) -> Result<Vec<Change>, String> {
    let changes: Vec<Change> = serde_json::from_str(payload).map_err(|error| error.to_string())?;
    cadcraft_collab::apply(drawing, &changes).map_err(|error| error.to_string())?;
    Ok(changes)
}

fn client(address: &str, token: &str, actor: &str) -> LiveClient<LiveSocket> {
    let socket =
        LiveSocket::connect(&format!("ws://{address}/ws"), Auth::new(Token::new(token), actor, "plan.dxf")).expect("the socket dials the host");
    LiveClient::new(socket, document(), Drawing::new_metric(), 0)
}

/// One change set published through the host's socket reaches the peer that joins after it, and
/// the role the token names decides what a peer may do.
#[test]
fn a_change_set_published_over_the_host_reaches_a_peer_and_a_viewer_is_refused() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let address = listener.local_addr().expect("the bound address").to_string();
    let relay = Arc::new(LiveRelay::new(document(), Room::new(Drawing::new_metric(), executor)));
    let served = {
        let relay = Arc::clone(&relay);
        std::thread::spawn(move || host::serve(relay, document(), listener).expect("the host serves"))
    };

    let ann = client(&address, "edit.ann", "ann");
    let joined = ann
        .join(&document(), &JoinRequest { display: "ann".into(), role: Role::Edit, resume: Join::New })
        .expect("the editor joins through the host");
    assert_eq!(joined.peer.role, Role::Edit, "the host stamps the token's role");

    let scope = Scope::new("drawing");
    ann.acquire(&document(), &joined.session, &scope, 60_000).expect("the scope is free");
    let before = Drawing::new_metric();
    let after = with_point(1.0);
    let changes = diff(&before, &after, &Space::Model).expect("a change set");
    let payload = serde_json::to_vec(&changes).expect("the change set encodes");
    let sequence = ann
        .submit(&document(), &joined.session, Body::Command { scope: scope.clone(), payload: payload.clone() })
        .expect("the editor publishes through the host");
    assert_eq!(sequence.0, 1);
    assert!(ann.catch_up().expect("the editor catches up") >= 1);
    assert_eq!(super::count(&ann.drawing()), 1, "the relay executed the change set");

    let bob = client(&address, "edit.bob", "bob");
    bob.join(&document(), &JoinRequest { display: "bob".into(), role: Role::Edit, resume: Join::After(sequence) }).expect("the peer catches up");
    assert_eq!(super::count(&bob.drawing()), 1, "the join's tail carries the committed change set");

    let viewer = client(&address, "view.vic", "vic");
    let vic = viewer
        .join(&document(), &JoinRequest { display: "vic".into(), role: Role::Edit, resume: Join::New })
        .expect("a viewer joins; its requested role is only a hint");
    assert_eq!(vic.peer.role, Role::View, "the host stamped the token's view role");
    let refused = viewer.submit(&document(), &vic.session, Body::Command { scope, payload });
    assert_eq!(refused, Err(SessionError::ReadOnly), "a viewer cannot publish");

    // Presence rides the same socket: the editor's cursor is what the peer's snapshot reads.
    ann.publish(&document(), &joined.session, "cursor", b"1,2".to_vec()).expect("the cursor is published");
    let peers = bob.snapshot(&document()).expect("the peer reads presence");
    assert!(peers.iter().any(|peer| peer.kind == "cursor" && peer.payload == b"1,2"), "the peer sees the cursor");

    drop(served);
}

/// Compaction drops the journal records a snapshot covers; a peer that joins from zero afterwards
/// needs the snapshot itself. The host frames it on the wire ahead of the join answer, and the
/// joining client assembles it, resynchronises and enters at the snapshot's version.
#[test]
fn a_join_behind_a_compacted_journal_receives_the_snapshot_over_the_host() {
    let directory = std::env::temp_dir().join(format!("cadcraft-host-snapshot-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("the temporary directory is created");
    let store = Arc::new(FileJournal::open(directory.join("journal.bin")).expect("a fresh store opens"));
    let relay = LiveRelay::with_journal(document(), super::room(), store.clone()).expect("an empty store starts at zero");
    let ann = relay.join(&document(), &JoinRequest { display: "ann".into(), role: Role::Edit, resume: Join::New }).expect("the editor joins").session;
    let scope = Scope::new("model");
    relay.acquire(&document(), &ann, &scope, 60_000).expect("the scope is free");
    for payload in ["1.0", "2.0", "3.0", "4.0", "5.0"] {
        relay.submit(&document(), &ann, Body::Command { scope: scope.clone(), payload: payload.as_bytes().to_vec() }).expect("the command commits");
    }
    let compacted =
        compact(&relay, &store, |drawing| cadcraft_io::write_dxf(drawing).into_bytes()).expect("the journal compacts around the snapshot");
    assert_eq!(compacted.dropped, 5, "the snapshot covers every committed version");
    let stored = store.read_snapshot().expect("the snapshot reads back").expect("compaction wrote a snapshot");
    let drawing = cadcraft_io::read_dxf(&stored.bytes).expect("the snapshot is a drawing");
    let restored = Arc::new(
        LiveRelay::restore(document(), Snapshot { version: stored.version, drawing }, super::points, store)
            .expect("the compacted store restarts the relay"),
    );
    assert_eq!(restored.version(), 5);

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let address = listener.local_addr().expect("the bound address").to_string();
    let served = {
        let relay = Arc::clone(&restored);
        std::thread::spawn(move || host::serve(relay, document(), listener).expect("the host serves"))
    };

    let bob = client(&address, "edit.bob", "bob");
    let joined = bob
        .join(&document(), &JoinRequest { display: "bob".into(), role: Role::Edit, resume: Join::New })
        .expect("a peer behind the compacted journal joins with the snapshot sent over the wire");
    assert_eq!(joined.sequence.0, 5, "the join enters at the snapshot's version");
    assert_eq!(bob.version(), 5);
    assert_eq!(super::count(&bob.drawing()), 5, "the assembled snapshot carries the drawing");
    assert!(!bob.needs_snapshot(), "the replica is usable after the snapshot joined");

    drop(served);
}
