//! The transport-free half of a participant's shared session.
//!
//! A collaboration server owns the drawing and answers each operation with the change set it
//! caused (ADR 0001). [`Driver`] keeps the replica in step with those answers, holds the
//! requests that have not been answered yet and reports the state a sync indicator shows. It
//! speaks in versions and [`Change`] values, never in bytes: a socket, a browser event queue or
//! a test can all drive it, and the adapter's transport is added on top instead of here.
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

mod driver;

pub use driver::{Driver, DriverError, Event, Status};
pub use cadcraft_collab::{Change, CollabError};
