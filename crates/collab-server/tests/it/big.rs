//! A large drawing through the live contract (TASK.md §8): a snapshot larger than one frame joins
//! in 512 KiB chunks, a 10k+ entity change set applies at a peer, two clients converge, and the
//! join and apply time and the bytes in play are measured.
//!
//! The relay is the real [`LiveRelay`] over a [`Room`], not a hub shim: the join, the scope lock
//! and the journal are the ones the server runs. The room's executor accepts one serialized
//! change set as its command, applies it to the authoritative drawing and journals it — the same
//! seam the app's command layer fills with drawing commands.
//!
//! The numbers are printed with `--nocapture` and recorded in `docs/collab/STATUS.md`. Timing is
//! bounded loosely (a pathological regression fails; a loaded host does not make the suite
//! flaky). The footprint is the wire and replica size in bytes — what a joining client holds.

use std::sync::Arc;
use std::time::{Duration, Instant};

use cadcraft_collab::{Change, TableRenames, apply, diff};
use cadcraft_collab_client::{
    LiveAnswer, LiveCall, LiveEntry, LiveError, LiveJoin, LiveLink, LiveLinkError, LiveLock, LivePeer, LivePresence, LiveRoom, SNAPSHOT_CHUNK_BYTES,
    SnapshotAssembly, Status, Window, split_snapshot,
};
use cadcraft_collab_server::{LiveRelay, Room};
use cadcraft_doc::geom::Vec3;
use cadcraft_doc::{Common, Drawing, EntityKind, Line, Space};
use craft_live::{DocumentId, Join, JoinRequest, Joined, Presence, Role, Scope, Sequence, Session, SessionId, TextError, TextId, Texts};

/// More than the ten thousand entities TASK.md §8 asks for: the DXF snapshot must not fit one
/// 512 KiB chunk, so the join path is the chunked one.
const ENTITIES: usize = 12_000;

/// A join or an apply that takes longer than this is a regression, not a loaded host.
const SANITY: Duration = Duration::from_secs(60);

fn doc() -> DocumentId {
    DocumentId::new("big.dxf")
}

fn line(index: usize) -> EntityKind {
    let x = index as f64;
    EntityKind::Line(Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) })
}

fn drawing(entities: usize) -> Drawing {
    let mut drawing = Drawing::new_metric();
    for index in 0..entities {
        drawing.add(&Space::Model, Common::default(), line(index)).expect("a line");
    }
    drawing
}

fn count(drawing: &Drawing) -> usize {
    drawing.space(&Space::Model).map_or(0, |space| space.len())
}

/// The room's command layer for this conformance: the payload is the change set it journals.
fn executor(drawing: &mut Drawing, payload: &str) -> Result<Vec<Change>, String> {
    let changes: Vec<Change> = serde_json::from_str(payload).map_err(|error| error.to_string())?;
    apply(drawing, &changes).map_err(|error| error.to_string())?;
    Ok(changes)
}

fn open(link: &RelayLink, actor: &str, base: Drawing, version: u64) -> LiveRoom<RelayLink> {
    LiveRoom::open(link.clone(), doc(), actor, Role::Edit, Window { base, local: Vec::new(), renames: TableRenames::default() }, version)
        .expect("a room opens at the snapshot's version")
        .0
}

/// Run `step`, print the label with its duration and bound it by [`SANITY`].
fn measured<T>(label: &str, step: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let value = step();
    let elapsed = start.elapsed();
    println!("big drawing: {label} {elapsed:.2?}");
    assert!(elapsed < SANITY, "`{label}` took {elapsed:.2?}, over the {SANITY:.0?} sanity bound");
    (value, elapsed)
}

#[test]
fn a_large_drawing_joins_in_chunks_and_a_large_change_set_applies() {
    let base = drawing(ENTITIES);
    assert_eq!(count(&base), ENTITIES);

    // The host serialises the snapshot and splits it into the pieces a join posts.
    let (snapshot_bytes, _) = measured("serialize", || cadcraft_io::write_dxf(&base).into_bytes());
    let chunks = split_snapshot(0, &snapshot_bytes);
    assert!(chunks.len() > 1, "the snapshot is larger than one 512 KiB frame: {} bytes", snapshot_bytes.len());
    assert!(chunks.iter().all(|chunk| chunk.bytes.len() <= SNAPSHOT_CHUNK_BYTES));
    assert!(chunks.iter().all(|chunk| chunk.version == 0 && chunk.count == u32::try_from(chunks.len()).expect("a small chunk count")));
    let max_chunk = chunks.iter().map(|chunk| chunk.bytes.len()).max().unwrap_or(0);

    // The joining side assembles the chunks, then decodes what it reassembled.
    let (assembled, _) = measured("assemble", || {
        let mut assembly = SnapshotAssembly::new(0);
        let mut whole = None;
        for chunk in chunks.clone() {
            whole = assembly.push(chunk).expect("the sender's order");
        }
        whole.expect("the last chunk completes the snapshot")
    });
    assert_eq!(assembled.version, 0);
    assert_eq!(assembled.bytes, snapshot_bytes, "the chunks reassemble byte for byte");
    let (snapshot, _) = measured("decode", || cadcraft_io::read_dxf(&assembled.bytes).expect("the snapshot is a drawing"));
    assert_eq!(count(&snapshot), ENTITIES);

    let link = RelayLink::new(LiveRelay::new(doc(), Room::new(snapshot.clone(), executor)));
    let (mut ann, _) = measured("join", || open(&link, "ann", snapshot.clone(), assembled.version));
    let (mut bob, _) = measured("peer join", || open(&link, "bob", snapshot.clone(), assembled.version));
    assert_eq!(ann.version(), 0);
    assert_eq!(bob.version(), 0);

    // The engine adds a second batch: one ordered change set of 10k+ entity creations.
    let mut engine = snapshot.clone();
    for index in ENTITIES..ENTITIES * 2 {
        engine.add(&Space::Model, Common::default(), line(index)).expect("a second-batch line");
    }
    let changes = diff(&snapshot, &engine, &Space::Model).expect("a diff");
    let change_bytes = serde_json::to_vec(&changes).expect("the change set encodes");
    assert!(changes.len() >= ENTITIES, "the change set carries the whole batch: {}", changes.len());

    let (tick, _) = measured("submit and apply", || ann.tick(&engine, &TableRenames::default()).expect("ann feeds the batch"));
    assert!(tick.published, "ann published the batch under the drawing scope");
    assert_eq!(ann.version(), 1);
    assert_eq!(count(&ann.drawing()), ENTITIES * 2);

    let current = bob.drawing();
    let (peer_tick, _) = measured("peer catch-up", || bob.tick(&current, &TableRenames::default()).expect("bob catches up"));
    assert!(peer_tick.applied.is_some(), "the batch arrived in the tail");
    assert_eq!(bob.version(), 1);
    assert_eq!(bob.drawing().space(&Space::Model), engine.space(&Space::Model), "bob converged on the engine's drawing");
    assert_eq!(ann.drawing().space(&Space::Model), engine.space(&Space::Model), "ann converged on the engine's drawing");
    assert_eq!(ann.status(), Status::InSync);
    assert_eq!(bob.status(), Status::InSync);

    // The same 10k+ change set applied straight to a replica, without the wire.
    let (replica, _) = measured("direct apply", || {
        let mut replica = snapshot.clone();
        apply(&mut replica, &changes).expect("the change set applies");
        replica
    });
    assert_eq!(replica.space(&Space::Model), engine.space(&Space::Model));
    let replica_bytes = cadcraft_io::write_dxf(&replica).len();

    println!(
        "big drawing: {ENTITIES}+{ENTITIES} entities; snapshot {} bytes in {} chunks (max {max_chunk}); \
         assembled {} bytes; change set {} changes, {} bytes; replica {} bytes",
        snapshot_bytes.len(),
        chunks.len(),
        assembled.bytes.len(),
        changes.len(),
        change_bytes.len(),
        replica_bytes,
    );
}

/// The client's envelope over the real relay: the same calls the host puts on its wire.
#[derive(Clone)]
struct RelayLink(Arc<LiveRelay>);

impl RelayLink {
    fn new(relay: LiveRelay) -> Self {
        RelayLink(Arc::new(relay))
    }

    fn relay(&self) -> &LiveRelay {
        &self.0
    }

    fn handle(&self, call: LiveCall) -> Result<LiveAnswer, LiveLinkError> {
        let relay = self.relay();
        match call {
            LiveCall::Join { document, display, role, resume } => {
                let resume = match resume {
                    LiveJoin::Session { session } => Join::Session(SessionId::new(session)),
                    LiveJoin::After { sequence } => Join::After(Sequence(sequence)),
                    LiveJoin::New => Join::New,
                };
                match relay.join(&DocumentId::new(document), &JoinRequest { display, role: role.into(), resume }) {
                    Ok(joined) => Ok(joined_answer(joined)),
                    Err(error) => Ok(LiveAnswer::Refused { error: error.into() }),
                }
            }
            LiveCall::Acquire { document, session, scope, ttl_ms } => {
                let held = relay.acquire(&DocumentId::new(document), &SessionId::new(session), &Scope::new(scope), ttl_ms);
                Ok(match held {
                    Ok(lock) => LiveAnswer::Lock {
                        scope: lock.scope.as_str().to_owned(),
                        session: lock.session.as_str().to_owned(),
                        expires_in_ms: lock.expires_in_ms,
                    },
                    Err(error) => LiveAnswer::Refused { error: error.into() },
                })
            }
            LiveCall::Refresh { document, session, scope, ttl_ms } => {
                let held = relay.refresh(&DocumentId::new(document), &SessionId::new(session), &Scope::new(scope), ttl_ms);
                Ok(match held {
                    Ok(lock) => LiveAnswer::Lock {
                        scope: lock.scope.as_str().to_owned(),
                        session: lock.session.as_str().to_owned(),
                        expires_in_ms: lock.expires_in_ms,
                    },
                    Err(error) => LiveAnswer::Refused { error: error.into() },
                })
            }
            LiveCall::Release { document, session, scope } => {
                let released = relay.release(&DocumentId::new(document), &SessionId::new(session), &Scope::new(scope));
                Ok(match released {
                    Ok(()) => LiveAnswer::Done,
                    Err(error) => LiveAnswer::Refused { error: error.into() },
                })
            }
            LiveCall::Submit { document, session, body } => {
                let submitted = relay.submit(&DocumentId::new(document), &SessionId::new(session), body.into());
                Ok(match submitted {
                    Ok(sequence) => LiveAnswer::Sequence { sequence: sequence.0 },
                    Err(error) => LiveAnswer::Refused { error: error.into() },
                })
            }
            LiveCall::Leave { document, session } => {
                let left = Session::leave(relay, &DocumentId::new(document), &SessionId::new(session));
                Ok(match left {
                    Ok(()) => LiveAnswer::Done,
                    Err(error) => LiveAnswer::Refused { error: error.into() },
                })
            }
            LiveCall::Publish { document, session, kind, payload } => {
                let published = relay.publish(&DocumentId::new(document), &SessionId::new(session), &kind, payload);
                Ok(match published {
                    Ok(()) => LiveAnswer::Done,
                    Err(error) => LiveAnswer::Refused { error: presence_live_error(error) },
                })
            }
            LiveCall::Presence { document } => match relay.snapshot(&DocumentId::new(document)) {
                Ok(peers) => Ok(LiveAnswer::Presence { peers: peers.into_iter().map(LivePresence::from).collect() }),
                Err(error) => Ok(LiveAnswer::Refused { error: presence_live_error(error) }),
            },
            LiveCall::LeavePresence { document, session } => {
                let left = Presence::leave(relay, &DocumentId::new(document), &SessionId::new(session));
                Ok(match left {
                    Ok(()) => LiveAnswer::Done,
                    Err(error) => LiveAnswer::Refused { error: presence_live_error(error) },
                })
            }
            LiveCall::CreateText { document, text, .. } => {
                let created = relay.create(&DocumentId::new(document), &TextId::new(text));
                Ok(match created {
                    Ok(_) => LiveAnswer::Done,
                    Err(error) => LiveAnswer::Refused { error: text_live_error(error) },
                })
            }
            LiveCall::ApplyText { document, text, operation, .. } => {
                let operation = match operation.to_op() {
                    Ok(operation) => operation,
                    Err(message) => return Ok(LiveAnswer::Refused { error: LiveError::Invalid { message } }),
                };
                let document = DocumentId::new(document);
                let text = TextId::new(text);
                Ok(match relay.apply(&document, &text, &operation).and_then(|_| relay.text(&document, &text)) {
                    Ok(text) => LiveAnswer::Text { text },
                    Err(error) => LiveAnswer::Refused { error: text_live_error(error) },
                })
            }
            LiveCall::ReadText { document, text, .. } => Ok(match relay.text(&DocumentId::new(document), &TextId::new(text)) {
                Ok(text) => LiveAnswer::Text { text },
                Err(error) => LiveAnswer::Refused { error: text_live_error(error) },
            }),
        }
    }
}

impl LiveLink for RelayLink {
    fn call(&mut self, call: LiveCall) -> Result<LiveAnswer, LiveLinkError> {
        self.handle(call)
    }
}

fn joined_answer(joined: Joined) -> LiveAnswer {
    LiveAnswer::Joined {
        session: joined.session.as_str().to_owned(),
        peer: LivePeer::from(joined.peer),
        relay: joined.relay.as_str().to_owned(),
        sequence: joined.sequence.0,
        replica: joined.replica.0,
        resumed: joined.resumed,
        tail: joined.tail.iter().map(LiveEntry::from).collect(),
        locks: joined.locks.into_iter().map(LiveLock::from).collect(),
    }
}

fn presence_live_error(error: craft_live::PresenceError) -> LiveError {
    match error {
        craft_live::PresenceError::Absent => LiveError::Absent,
        craft_live::PresenceError::UnknownSession => LiveError::UnknownSession,
    }
}

fn text_live_error(error: TextError) -> LiveError {
    match error {
        TextError::Absent => LiveError::Absent,
        TextError::Unknown => LiveError::Invalid { message: "unknown text".into() },
        TextError::Invalid => LiveError::Invalid { message: "the engine rejected the operation".into() },
    }
}
