//! The half of a participant's shared session that owns no wire.
//!
//! A collaboration server owns the drawing and answers each operation with the change set it
//! caused (ADR 0001). [`Driver`] keeps the replica in step with those answers, holds the
//! requests that have not been answered yet and reports the state a sync indicator shows. It
//! speaks in versions and [`Change`] values, never in bytes: a socket, a browser event queue or
//! a test can all drive it.
//!
//! [`Transport`] is the seam under a [`Session`]: it takes a request by id and payload and hands
//! back answers by version and change set, without naming a frame or a socket. [`Loopback`] is
//! both ends of a link inside one process, so the session's resend, reconnect and gap paths are
//! exercised without a server. [`HostBridge`] is the host's link and answer inbox, [`Channel`]
//! the pair of queues a socket reader and writer use; the frame format and the socket stay on
//! the host's side of the seam.
//!
//! [`ClientMsg`] and [`ServerMsg`] are the frame format a socket speaks, and [`Socket`] is that
//! format over a [`Link`]: the native link dials RFC 6455, and a browser host builds one over
//! its own link. Both feed the same [`Inbox`], so the driver and the session stay unchanged.
//!
//! [`Presence`] keeps who else is in the session and where they are. It is ephemeral and latest
//! wins per window: it never enters a version, the journal or a snapshot, and an answer that
//! stopped coming disappears after the time to live without a leave message.
//!
//! [`LiveClient`] is the client half of the RFC-0020 contract (`craft-live`): the join, the
//! opaque scope locks, `submit` with its sequence and the resume tail, carried over a [`LiveLink`]
//! as a JSON envelope the host puts on its wire. It owns a [`Driver`]: the tail is applied in
//! version order and a gap asks for a snapshot.
//!
//! The driver does not execute commands locally. The authoritative result is the server's, and a
//! replica that applied the same command itself could diverge from it (a global solver, derived
//! geometry). Optimistic execution belongs on top of this layer, with a rollback to the
//! confirmed version.
//!
//! # Example
//!
//! ```
//! use cadcraft_collab::diff;
//! use cadcraft_collab_client::{Driver, Event};
//! use cadcraft_doc::{Drawing, EntityKind, Point, Space};
//! use cadcraft_doc::geom::Vec3;
//!
//! let mut before = Drawing::new_metric();
//! let mut after = before.clone();
//! let point = Point { p: Vec3::new(1.0, 0.0, 0.0), angle: 0.0 };
//! after.add(&Space::Model, Default::default(), EntityKind::Point(point)).expect("a point");
//!
//! let changes = diff(&before, &after, &Space::Model).expect("a diff");
//! let mut driver = Driver::new(before, 0);
//! let answer = driver.answer(1, &changes, None).expect("an answer");
//! assert_eq!(answer, Event::Applied { version: 1 });
//! assert_eq!(driver.drawing().space(&Space::Model), after.space(&Space::Model));
//! ```

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
mod cabinet;
mod driver;
mod history;
mod live;
mod presence;
mod room;
mod session;
mod snapshot;
mod text;
mod transport;

#[cfg(not(target_arch = "wasm32"))]
pub use cabinet::{ANSWER_LIMIT, Cabinet, CabinetError, JOIN_TOKEN_WAIT, JoinTicket, now_ms};
pub use cadcraft_collab::{Change, CollabError};
pub use driver::{Driver, DriverError, Event, Status};
pub use history::{LiveHistory, Step, inverse_of};
pub use live::{
    FrameError, LiveAnswer, LiveBody, LiveCall, LiveClient, LiveEntry, LiveError, LiveJoin, LiveLink, LiveLinkError, LiveLock, LivePeer,
    LivePresence, LiveRole, changes_in_tail, changes_of,
};
pub use presence::{Participant, Place, Presence, Role, Selection, participants, place_payload, selection_payload};
pub use room::{DRAWING_SCOPE, LOCK_TTL_MS, LiveRoom, Resume, RoomError, Tick, Waiting, Window};
pub use session::{Outcome, Session};
pub use snapshot::{SNAPSHOT_CHUNK_BYTES, SnapshotAssembly, SnapshotBytes, SnapshotChunk, SnapshotError, SnapshotReceiver, assemble, split_snapshot};
pub use text::{
    TextAddress, TextDraft, TextStore, attdef_text_id, attribute_text_id, mtext_text_id, parse_text_id, read_text, text_text_id, write_text,
};
pub use transport::{
    APP, Auth, AuthError, Authenticator, Channel, Claims, ClientMsg, Events, HostBridge, HostLink, Inbox, Incoming, Link, LinkError, LinkEvent,
    LiveSocket, Loopback, Outgoing, ServerMsg, Socket, SocketEvent, Token, Transport, TransportError, WireError,
};
