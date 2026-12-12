//! Why a change set could not be applied.

use cadcraft_doc::{Handle, Space};

use crate::table::RecordKind;

/// A change set that does not fit the drawing it is applied to.
///
/// Every variant is a protocol error, not a user error: the authoritative server and the client
/// disagree about state, and the client must resynchronise from a snapshot instead of guessing.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CollabError {
    #[error("no such space {0:?}")]
    NoSpace(Space),
    #[error("no such entity {}", .0.hex())]
    NoEntity(Handle),
    #[error("entity {} already exists", .0.hex())]
    Duplicate(Handle),
    #[error("anchor {} is missing", .0.hex())]
    NoAnchor(Handle),
    #[error("the change names entity {} but carries {}", .change.hex(), .entity.hex())]
    HandleMismatch { change: Handle, entity: Handle },
    #[error("no such layer `{0}`")]
    NoLayer(String),
    #[error("no such {0:?} record `{1}`")]
    NoRecord(RecordKind, String),
    #[error("a {0:?} named `{1}` already exists")]
    DuplicateName(RecordKind, String),
    #[error("no such constraint {}", .0)]
    NoConstraint(u32),
    #[error("constraint {} already exists", .0)]
    DuplicateConstraint(u32),
    #[error("the change names constraint {} but carries {}", .change, .constraint)]
    ConstraintMismatch { change: u32, constraint: u32 },
    #[error("{0}")]
    InvalidName(String),
}
