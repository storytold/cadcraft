//! The cabinet's save job for a commit plan, and the answer it takes.
//!
//! The cabinet owns the file (RFC-0020 surface 5). A room posts one save job — `{fileId, name,
//! bytes, sha256, version, expectedVersion, notSaved, unsupported}` — and the answer decides what
//! the room does next: a saved entry hands back the etag the next commit is checked against, a
//! stale etag is a conflict that keeps the previous version and leaves the built bytes as a copy
//! the user saves (TASK.md §6, ADR-0009), and any other refusal publishes nothing.
//!
//! Both lists ADR-0009 requires travel in the job and in every answer: `notSaved` is what the
//! format leaves out, `unsupported` is what the drawing holds that CADCraft does not model. The
//! cabinet writes both to the audit and shows them to the user before it takes a new version; a
//! refusal carries the same lists so the loss is still named when nothing is published.
//!
//! This is a mapping, not a second protocol: the contract types (`craft_cloud::Entry::etag`/
//! `writable`, `Event::Saved`, `Fault::Conflict`) live in `craft-libs` and the endpoint lives
//! outside the repository, so the adapter keeps the shape and the decisions here, and the host
//! translates them onto the wire it already speaks.

use std::collections::BTreeMap;

use cadcraft_doc::Unsupported;
use cadcraft_engine::cmd::file::not_saved_message;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::CommitPlan;

/// What a commit leaves behind: the format's losses and the drawing's unmodeled objects.
///
/// Both lists are what ADR-0009 makes mandatory in the exchange. [`CommitPlan`] computes them;
/// this type carries them into the cabinet's save job and back in its answer without deciding
/// anything — [`crate::may_publish`] alone decides whether the file may be published.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitLists {
    /// What the format leaves out, by object type (ADR-0009 `notSaved`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub not_saved: BTreeMap<String, usize>,
    /// What the drawing holds that CADCraft does not model at all.
    #[serde(default, skip_serializing_if = "Unsupported::is_empty")]
    pub unsupported: Unsupported,
}

impl CommitLists {
    /// The lists of `plan`.
    pub fn of(plan: &CommitPlan) -> Self {
        CommitLists { not_saved: plan.not_saved.clone(), unsupported: plan.unsupported.clone() }
    }

    /// Whether the commit leaves nothing behind: the file keeps every object and CADCraft models
    /// every one of them.
    pub fn is_empty(&self) -> bool {
        self.not_saved.is_empty() && self.unsupported.is_empty()
    }

    /// What the user must be told when a file with these lists is committed: what CADCraft does
    /// not model and what the format leaves out. `None` when there is nothing to say; nothing here
    /// blocks the commit.
    pub fn warning(&self) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        if let Some(message) = self.unsupported.message() {
            parts.push(message);
        }
        if let Some(message) = not_saved_message(&self.not_saved) {
            parts.push(message);
        }
        (!parts.is_empty()).then(|| parts.join(". "))
    }
}

/// One save job for the cabinet: the file, its digest, the version it was taken at, and both
/// loss lists.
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
    /// Both lists of ADR-0009: the cabinet writes them to the audit and shows them to the user
    /// before it takes this version.
    #[serde(flatten)]
    pub lists: CommitLists,
}

impl Publication {
    /// Build the save job for `plan`, publishing it as `file_id`/`name`.
    ///
    /// The digest is computed here rather than taken from the caller, so the job and the bytes it
    /// names cannot disagree; the bytes and the loss lists come from the same plan. A plan the
    /// room may not publish silently still builds a job: the caller decides with
    /// [`crate::may_publish`] before posting it.
    pub fn new(plan: &CommitPlan, file_id: impl Into<String>, name: impl Into<String>, expected_version: Option<impl Into<String>>) -> Self {
        Publication {
            file_id: file_id.into(),
            name: name.into(),
            bytes: plan.bytes.clone(),
            sha256: digest(&plan.bytes),
            version: plan.version,
            expected_version: expected_version.map(Into::into),
            lists: CommitLists::of(plan),
        }
    }

    /// What the user must be told about this job, before the cabinet takes the version.
    pub fn warning(&self) -> Option<String> {
        self.lists.warning()
    }

    /// `fileId:version:sha256`: names one save job, so a later answer or retry is matched to it.
    pub fn identity(&self) -> String {
        format!("{}:{}:{}", self.file_id, self.version, self.sha256)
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
        /// The same lists the save job carried, echoed so the room knows what the cabinet
        /// recorded in its audit (ADR-0009: `notSaved` before and after the write).
        lists: CommitLists,
    },
    /// The entry moved on since `expected_version` (`Fault::Conflict`): the previous version
    /// stays, and the built bytes become a copy the user saves.
    Conflict {
        /// The lists the copy keeps: a conflict refuses the overwrite, not the warning.
        lists: CommitLists,
    },
    /// The cabinet refused the job for another reason; nothing is published.
    Refused {
        /// What the cabinet reported.
        reason: String,
        /// Both lists of the refused file: the cabinet audited them even though it published
        /// nothing, and the user is shown them beside the refusal.
        lists: CommitLists,
    },
}

impl Answer {
    /// The cabinet took the job as the new version.
    pub fn saved(etag: impl Into<String>, lists: CommitLists) -> Self {
        Answer::Saved { etag: etag.into(), lists }
    }

    /// The built bytes become a copy the user saves; the previous version stays.
    pub fn conflict(lists: CommitLists) -> Self {
        Answer::Conflict { lists }
    }

    /// Any other refusal: nothing is published, and the lists still name what the file left out.
    pub fn refused(reason: impl Into<String>, lists: CommitLists) -> Self {
        Answer::Refused { reason: reason.into(), lists }
    }

    /// Both lists of ADR-0009, whatever the cabinet decided: the same ones the save job carried.
    pub fn lists(&self) -> &CommitLists {
        match self {
            Answer::Saved { lists, .. } | Answer::Conflict { lists } | Answer::Refused { lists, .. } => lists,
        }
    }

    /// What the user must be told about the file this answer is about; `None` when the file
    /// leaves nothing behind.
    pub fn warning(&self) -> Option<String> {
        self.lists().warning()
    }

    /// Whether the room must keep the built bytes: a conflict refuses the overwrite but not the
    /// file, so the user can save it as a copy (TASK.md §6).
    pub fn keeps_copy(&self) -> bool {
        matches!(self, Answer::Conflict { .. })
    }

    /// Whether the cabinet took this job as the new version.
    pub fn published(&self) -> bool {
        matches!(self, Answer::Saved { .. })
    }

    /// The etag the next commit is checked against, once the cabinet has taken this one.
    pub fn etag(&self) -> Option<&str> {
        match self {
            Answer::Saved { etag, .. } => Some(etag),
            Answer::Conflict { .. } | Answer::Refused { .. } => None,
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
    use cadcraft_doc::Unsupported;

    fn plan(version: u64, bytes: &[u8]) -> CommitPlan {
        CommitPlan { version, bytes: bytes.to_vec(), not_saved: Default::default(), unsupported: Default::default() }
    }

    fn lists() -> CommitLists {
        CommitLists {
            not_saved: [("ACAD_PROXY_ENTITY".to_string(), 2)].into(),
            unsupported: Unsupported { types: [("ACAD_PROXY_ENTITY".to_string(), 2)].into(), proxies: 2, ..Default::default() },
        }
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
    fn a_publication_carries_both_lists_without_touching_the_bytes() {
        let mut plan = plan(7, b"abc");
        plan.not_saved = lists().not_saved;
        plan.unsupported = lists().unsupported;

        let publication = Publication::new(&plan, "file-1", "Drawing1.dxf", None::<String>);
        assert_eq!(publication.lists, lists());
        assert_eq!(publication.bytes, plan.bytes, "the job names the plan's own bytes");
        assert_eq!(publication.sha256, digest(&plan.bytes));
        assert_eq!(publication.warning(), plan.warning(), "the job says what the plan says");

        let json = serde_json::to_value(&publication).expect("a save job is JSON");
        assert_eq!(json["notSaved"]["ACAD_PROXY_ENTITY"], 2, "{json}");
        assert_eq!(json["unsupported"]["types"]["ACAD_PROXY_ENTITY"], 2, "{json}");
        assert_eq!(json["unsupported"]["proxies"], 2, "{json}");
    }

    #[test]
    fn a_clean_file_sends_empty_lists_and_no_warning() {
        let publication = Publication::new(&plan(1, b"x"), "file-1", "Drawing1.dxf", None::<String>);
        assert!(publication.lists.is_empty());
        assert!(publication.warning().is_none());
        let json = serde_json::to_value(&publication).expect("a save job is JSON");
        assert!(json.get("notSaved").is_none(), "an empty list is not sent: {json}");
        assert!(json.get("unsupported").is_none(), "an empty list is not sent: {json}");
    }

    #[test]
    fn a_refusal_carries_the_same_lists_and_warning() {
        let refused = Answer::refused("policy", lists());
        assert!(!refused.published());
        assert!(!refused.keeps_copy());
        assert_eq!(refused.etag(), None);
        assert_eq!(refused.lists(), &lists());
        let warning = refused.warning().expect("a refused lossy file still names its loss");
        assert!(warning.contains("ACAD_PROXY_ENTITY"), "{warning}");
    }

    #[test]
    fn a_conflict_keeps_the_bytes_for_a_copy_and_publishes_nothing() {
        let conflict = Answer::conflict(lists());
        assert!(conflict.keeps_copy());
        assert!(!conflict.published());
        assert_eq!(conflict.etag(), None);

        let saved = Answer::saved("etag-8", lists());
        assert!(saved.published());
        assert!(!saved.keeps_copy());
        assert_eq!(saved.etag(), Some("etag-8"));
        assert_eq!(saved.lists(), &lists());
    }
}
