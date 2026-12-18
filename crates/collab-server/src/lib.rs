//! The authoritative half of a shared session, behind the same seam as the replica.
//!
//! [`Room`] owns the drawing, applies one command at a time and answers with the change set the
//! command produced. It is the only writer: it assigns the monotonic [`Room::version`], keeps the
//! answers the retry window still holds (ADR 0003) and hands a joining participant a [`Snapshot`]
//! to resynchronise from. [`Net`] wires several [`Session`](cadcraft_collab_client::Session)s to
//! one room inside the process: each participant gets an [`Endpoint`] that is an
//! [`impl Transport`](cadcraft_collab_client::Transport), so the driver, the session and the
//! presence view stay exactly as the client built them.
//!
//! The room executes commands through an [`Executor`], not through a shell: an application
//! supplies the command layer (the CADCraft engine in production, a small parser in tests), so
//! this crate owns the order, the versions, the retry window, the snapshots and the presence
//! handoff without depending on a UI or a file format. The frame format and the socket stay on the
//! host's side of the seam; [`Listener`] and [`TlsListener`] are the HTTP surface and the TLS
//! termination that side runs, over a host-supplied certificate file. The same surface answers
//! `GET /metrics` from the [`Counters`] a host wires into the relay, the store and the listener;
//! the scrape publishes counts and sizes only, never a drawing or a token.
//!
//! Presence is ephemeral (ADR 0006): [`Room::announce`] stamps the role the host resolved and
//! [`Net`] fans the latest view out, but nothing here enters a version, a snapshot or the retry
//! window. A window that stops talking disappears after the client's time to live; [`Endpoint::leave`]
//! removes it at once.
//!
//! [`LiveRelay`] is the RFC-0020 contract (`craft-live`) over the same room, on the shared
//! `craft-live-relay` backend: sessions, replicas, scope locks, ordered sequences and ephemeral
//! presence, with the journal tail handed to a joining peer as change-set frames. The room, the
//! versions and the change sets stay the seam under it.
//!
//! # Example
//!
//! ```
//! use cadcraft_collab::{diff, Change};
//! use cadcraft_collab_client::{Driver, Role, Session};
//! use cadcraft_collab_server::{Executor, Net, Peer, Room};
//! use cadcraft_doc::geom::Vec3;
//! use cadcraft_doc::{Common, Drawing, EntityKind, Point, Space};
//!
//! let executor = |drawing: &mut Drawing, payload: &str| -> Result<Vec<Change>, String> {
//!     let before = drawing.clone();
//!     let x: f64 = payload.parse().map_err(|_| "a number is expected".to_string())?;
//!     drawing.add(&Space::Model, Common::default(), EntityKind::Point(Point { p: Vec3::new(x, 0.0, 0.0), angle: 0.0 })).map_err(|e| e.to_string())?;
//!     diff(&before, drawing, &Space::Model).map_err(|e| e.to_string())
//! };
//! let net = Net::new(Room::new(Drawing::new_metric(), executor));
//! let link = net.join(Peer::new("ann", "w1", Role::Editor), 0);
//! let snapshot = link.snapshot();
//! let mut session = Session::new(Driver::new(snapshot.drawing, snapshot.version), link);
//! session.submit("a1", "1.0").expect("the request is handed to the room");
//! assert_eq!(session.poll().len(), 1);
//! assert_eq!(session.driver().version(), 1);
//! ```

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod compaction;
mod endpoint;
#[cfg(not(target_arch = "wasm32"))]
pub mod host;
mod journal;
mod live;
mod metrics;
mod net;
mod room;
mod store;
#[cfg(not(target_arch = "wasm32"))]
mod tls;
mod window;

pub use compaction::{compact, retain};
pub use endpoint::{
    CONTRACT_VERSION, Cabinet, DEFAULT_MAX_CONNECTIONS, Health, JoinToken, Limits, Listener, MAX_HEAD, Method, Request, RequestError, Response,
    TokenRefusal, Version, route, serve_one,
};
pub use journal::{DEFAULT_JOURNAL, Entry, Journal, ReplayError};
pub use live::{Checkpoint, FrameError, LiveRelay, Replay, RestoreError, adapter_role, changes_in_tail, changes_of, contract_role};
pub use metrics::{Counters, MAX_FRAME_BYTES, Metrics, PeerGuard};
pub use net::{Endpoint, Net, PresenceEvent};
pub use room::{Answer, Executor, MAX_ENTITIES_PER_OPERATION, Peer, Refusal, RefusalReason, Room, RoomLimits, Snapshot, VisiblePage};
pub use store::{Compacted, FileJournal, Retention, SNAPSHOT_MAGIC, STORE_MAGIC, STORE_RECORD_LIMIT, StoreError, StoredSnapshot};
#[cfg(not(target_arch = "wasm32"))]
pub use tls::{TlsError, TlsListener, server_config};
pub use window::{DEFAULT_RETRY_WINDOW, RetryWindow};
