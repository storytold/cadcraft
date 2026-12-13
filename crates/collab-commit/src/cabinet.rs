//! The cabinet's save job for a commit plan, and the answer it takes.
//!
//! The cabinet owns the file (RFC-0020 surface 5). A room posts one save job — `{fileId, name,
//! bytes, sha256, version, expectedVersion}` — and the answer decides what the room does next: a
//! saved entry hands back the etag the next commit is checked against, a stale etag is a conflict
//! that keeps the previous version and leaves the built bytes as a copy the user saves (TASK.md
//! §6, ADR-0009), and any other refusal publishes nothing.
//!
//! This is a mapping, not a second protocol: the contract types (`craft_cloud::Entry::etag`/
//! `writable`, `Event::Saved`, `Fault::Conflict`) live in `craft-libs` and the endpoint lives
//! outside the repository, so the adapter keeps the shape and the decisions here, and the host
//! translates them onto the wire it already speaks.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::CommitPlan;

/// One save job for the cabinet: the file, its digest, and the version it was taken at.
///
/// `expected_version` is the etag of the previous commit (`craft_cloud::Entry::etag`). It is
/// absent on the first commit and after the room restarted from a checkpoint the cabinet never
/// took: the host then sends no precondition and takes a new entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Publication {
    /// The cabinet file the drawing is stored as.
    pub file_id: String,
    /// The name the cabinet shows.
    pub name: String,
    /// The file bytes, written from the authoritative drawing at `version`.
    pub bytes: Vec<u8>,
    /// SHA-256 of `bytes`, lowercase hex: what the cabinet checks before it takes the file.
    pub sha256: String,
    /// The drawing's version the bytes were written from.
    pub version: u64,
    /// The etag of the previous commit, when the cabinet already has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_version: Option<String>,
}

impl Publication {
    /// Build the save job for `plan`, publishing it as `file_id`/`name`.
    ///
    /// The digest is computed here rather than taken from the caller, so the job and the bytes it
    /// names cannot disagree. A plan the room may not publish silently still builds a job: the
    /// caller decides with [`crate::may_publish`] before posting it.
    pub fn new(plan: &CommitPlan, file_id: impl Into<String>, name: impl Into<String>, expected_version: Option<impl Into<String>>) -> Self {
        Publication {
            file_id: file_id.into(),
            name: name.into(),
            bytes: plan.bytes.clone(),
            sha256: digest(&plan.bytes),
            version: plan.version,
            expected_version: expected_version.map(Into::into),
        }
    }
}

/// The cabinet's answer to one save job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The cabinet took the file as the new version; `etag` is the next commit's
    /// `expected_version`.
    Saved {
        /// The entry's new etag.
        etag: String,
    },
    /// The entry moved on since `expected_version` (`Fault::Conflict`): the previous version
    /// stays, and the built bytes become a copy the user saves.
    Conflict,
    /// The cabinet refused the job for another reason; nothing is published.
    Refused {
        /// What the cabinet reported.
        reason: String,
    },
}

impl Answer {
    /// Whether the room must keep the built bytes: a conflict refuses the overwrite but not the
    /// file, so the user can save it as a copy (TASK.md §6).
    pub fn keeps_copy(&self) -> bool {
        matches!(self, Answer::Conflict)
    }

    /// Whether the cabinet took this job as the new version.
    pub fn published(&self) -> bool {
        matches!(self, Answer::Saved { .. })
    }

    /// The etag the next commit is checked against, once the cabinet has taken this one.
    pub fn etag(&self) -> Option<&str> {
        match self {
            Answer::Saved { etag } => Some(etag),
            Answer::Conflict | Answer::Refused { .. } => None,
        }
    }
}

/// SHA-256 of `bytes` as lowercase hex.
pub fn digest(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    let mut out = String::with_capacity(hash.len() * 2);
    for byte in hash {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(version: u64, bytes: &[u8]) -> CommitPlan {
        CommitPlan { version, bytes: bytes.to_vec(), not_saved: Default::default(), unsupported: Default::default() }
    }

    #[test]
    fn a_publication_names_the_file_and_its_digest() {
        let publication = Publication::new(&plan(7, b"abc"), "file-1", "Drawing1.dxf", Some("etag-6"));
        assert_eq!(publication.version, 7);
        assert_eq!(publication.expected_version.as_deref(), Some("etag-6"));
        assert_eq!(publication.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(publication.sha256, digest(b"abc"));
    }

    #[test]
    fn the_first_commit_carries_no_precondition() {
        let publication = Publication::new(&plan(1, b"x"), "file-1", "Drawing1.dxf", None::<String>);
        assert!(publication.expected_version.is_none(), "the first commit sends no precondition");
    }

    #[test]
    fn a_conflict_keeps_the_bytes_for_a_copy_and_publishes_nothing() {
        let conflict = Answer::Conflict;
        assert!(conflict.keeps_copy());
        assert!(!conflict.published());
        assert_eq!(conflict.etag(), None);

        let saved = Answer::Saved { etag: "etag-8".into() };
        assert!(saved.published());
        assert!(!saved.keeps_copy());
        assert_eq!(saved.etag(), Some("etag-8"));
    }
}
