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
//! This is a mapping, not a second protocol: the cabinet job keeps its wire shape while its
//! vocabulary is the shared cloud contract — [`Entry`] (`etag`/`writable`, from `craft-cloud`),
//! and [`Event::Saved`]/[`Fault::Conflict`] (`craft-cloud-ui`, feature `cloud`). The endpoint
//! lives outside the repository, so the adapter keeps the decisions here and the host translates
//! them onto the wire it already speaks.

use std::collections::BTreeMap;

use cadcraft_doc::Unsupported;
use cadcraft_engine::cmd::file::not_saved_message;
use craft_cloud::{Entry, EntryKind};
use craft_cloud_ui::cloud::{Event, Fault};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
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
/// The target is the contract's [`Entry`]: its `id` is the cabinet's `fileId`, its `name` the
/// displayed name, and its `etag` the etag of the previous commit (`expectedVersion`). The etag is
/// absent on the first commit and after the room restarted from a checkpoint the cabinet never
/// took: the host then sends no precondition and takes a new entry. The wire job keeps the same
/// JSON fields as before — `{fileId, name, bytes, sha256, version, expectedVersion, notSaved,
/// unsupported}` — so the cabinet does not learn a second protocol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Publication {
    /// The file the cabinet stores, as the cloud contract describes it. `etag` is the previous
    /// commit's etag; the room proposes the write, so `writable` is set on the saved entry.
    pub entry: Entry,
    /// The file bytes, written from the authoritative drawing at `version`.
    pub bytes: Vec<u8>,
    /// SHA-256 of `bytes`, lowercase hex: what the cabinet checks before it takes the file.
    pub sha256: String,
    /// The drawing's version the bytes were written from.
    pub version: u64,
    /// Both lists of ADR-0009: the cabinet writes them to the audit and shows them to the user
    /// before it takes this version.
    pub lists: CommitLists,
}

/// The save job as the cabinet's wire speaks it: the same fields the host already posts.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublicationOnWire<'a> {
    file_id: &'a str,
    name: &'a str,
    bytes: &'a [u8],
    sha256: &'a str,
    version: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    expected_version: Option<&'a str>,
    #[serde(flatten)]
    lists: &'a CommitLists,
}

/// The wire job read back into a [`Publication`].
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PublicationFromWire {
    file_id: String,
    name: String,
    bytes: Vec<u8>,
    sha256: String,
    version: u64,
    #[serde(default)]
    expected_version: Option<String>,
    #[serde(flatten)]
    lists: CommitLists,
}

impl Serialize for Publication {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        PublicationOnWire {
            file_id: &self.entry.id,
            name: &self.entry.name,
            bytes: &self.bytes,
            sha256: &self.sha256,
            version: self.version,
            expected_version: self.expected_version(),
            lists: &self.lists,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Publication {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = PublicationFromWire::deserialize(deserializer)?;
        let entry = Entry {
            id: wire.file_id.clone(),
            room: wire.file_id,
            name: wire.name,
            path: String::new(),
            kind: EntryKind::File,
            size: u64::try_from(wire.bytes.len()).ok(),
            modified: None,
            mime: None,
            etag: wire.expected_version,
            writable: true,
            shared_by: None,
        };
        Ok(Publication { entry, bytes: wire.bytes, sha256: wire.sha256, version: wire.version, lists: wire.lists })
    }
}

impl Publication {
    /// Build the save job for `plan`, publishing it as `file_id`/`name`.
    ///
    /// The digest is computed here rather than taken from the caller, so the job and the bytes it
    /// names cannot disagree; the bytes and the loss lists come from the same plan. A plan the
    /// room may not publish silently still builds a job: the caller decides with
    /// [`crate::may_publish`] before posting it. `expected_version` is the etag of the previous
    /// commit (`Entry::etag`); `None` is the first commit.
    pub fn new(plan: &CommitPlan, file_id: impl Into<String>, name: impl Into<String>, expected_version: Option<impl Into<String>>) -> Self {
        let file_id = file_id.into();
        let size = u64::try_from(plan.bytes.len()).ok();
        let entry = Entry {
            id: file_id.clone(),
            room: file_id,
            name: name.into(),
            path: String::new(),
            kind: EntryKind::File,
            size,
            modified: None,
            mime: None,
            etag: expected_version.map(Into::into),
            writable: true,
            shared_by: None,
        };
        Self::from_entry(plan, entry)
    }

    /// Build the save job for `plan` over an [`Entry`] the host already holds: its `id`/`name`
    /// name the file and its `etag` is the previous commit's etag.
    pub fn from_entry(plan: &CommitPlan, mut entry: Entry) -> Self {
        entry.kind = EntryKind::File;
        entry.size = u64::try_from(plan.bytes.len()).ok();
        Publication { entry, bytes: plan.bytes.clone(), sha256: digest(&plan.bytes), version: plan.version, lists: CommitLists::of(plan) }
    }

    /// The cabinet file id (`Entry::id`).
    pub fn file_id(&self) -> &str {
        &self.entry.id
    }

    /// The displayed file name (`Entry::name`).
    pub fn name(&self) -> &str {
        &self.entry.name
    }

    /// The etag of the previous commit (`Entry::etag`), sent as `expectedVersion`.
    pub fn expected_version(&self) -> Option<&str> {
        self.entry.etag.as_deref()
    }

    /// Name the etag of the previous accepted commit without rebuilding the job (`Entry::etag`).
    pub fn set_expected(&mut self, etag: Option<String>) {
        self.entry.etag = etag;
    }

    /// The entry the cabinet returns after taking this job: the same file with the new etag and
    /// writable, which the next commit names as `expected_version`.
    pub fn saved_entry(&self, etag: impl Into<String>) -> Entry {
        let mut entry = self.entry.clone();
        entry.etag = Some(etag.into());
        entry.writable = true;
        entry.size = u64::try_from(self.bytes.len()).ok();
        entry
    }

    /// What the user must be told about this job, before the cabinet takes the version.
    pub fn warning(&self) -> Option<String> {
        self.lists.warning()
    }

    /// `fileId:version:sha256`: names one save job, so a later answer or retry is matched to it.
    pub fn identity(&self) -> String {
        format!("{}:{}:{}", self.entry.id, self.version, self.sha256)
    }
}

/// The cabinet's answer to one save job.
///
/// The outcome is the cloud contract's save result: `Ok(Entry)` is [`Event::Saved`] with the
/// cabinet's entry (`etag` and `writable`), `Err(Fault::Conflict)` is the stale-etag refusal that
/// keeps the previous version and leaves the built bytes as a copy the user saves, and
/// `Err(Fault::Refused(reason))` is any other refusal. The ADR-0009 lists stay beside the outcome
/// because the cabinet echoes them in every answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    outcome: Result<Entry, Fault>,
    lists: CommitLists,
}

impl Answer {
    /// The cabinet took the job as the new version; `entry` carries the new etag.
    pub fn saved(entry: Entry, lists: CommitLists) -> Self {
        Answer { outcome: Ok(entry), lists }
    }

    /// The entry moved on since `expected_version` (`Fault::Conflict`): the previous version
    /// stays, and the built bytes become a copy the user saves.
    pub fn conflict(lists: CommitLists) -> Self {
        Answer { outcome: Err(Fault::Conflict), lists }
    }

    /// The cabinet refused the job for another reason; nothing is published.
    pub fn refused(reason: impl Into<String>, lists: CommitLists) -> Self {
        Answer { outcome: Err(Fault::Refused(reason.into())), lists }
    }

    /// The answer as the cloud contract's save event, for the host's document id `uid`.
    pub fn event(&self, uid: u64) -> Event {
        Event::Saved { uid, entry: self.outcome.clone() }
    }

    /// The saved entry, when the cabinet took the job.
    pub fn entry(&self) -> Option<&Entry> {
        self.outcome.as_ref().ok()
    }

    /// The contract fault, when the cabinet refused or conflicted.
    pub fn fault(&self) -> Option<&Fault> {
        self.outcome.as_ref().err()
    }

    /// Both lists of ADR-0009, whatever the cabinet decided: the same ones the save job carried.
    pub fn lists(&self) -> &CommitLists {
        &self.lists
    }

    /// What the user must be told about the file this answer is about; `None` when the file
    /// leaves nothing behind.
    pub fn warning(&self) -> Option<String> {
        self.lists.warning()
    }

    /// Whether the room must keep the built bytes: a conflict refuses the overwrite but not the
    /// file, so the user can save it as a copy (TASK.md §6).
    pub fn keeps_copy(&self) -> bool {
        self.fault() == Some(&Fault::Conflict)
    }

    /// Whether the cabinet took this job as the new version.
    pub fn published(&self) -> bool {
        self.outcome.is_ok()
    }

    /// The etag the next commit is checked against, once the cabinet has taken this one.
    pub fn etag(&self) -> Option<&str> {
        self.entry().and_then(|entry| entry.etag.as_deref())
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
        assert_eq!(publication.entry.id, "file-1");
        assert_eq!(publication.entry.name, "Drawing1.dxf");
        assert_eq!(publication.expected_version(), Some("etag-6"));
        assert_eq!(publication.entry.etag.as_deref(), Some("etag-6"));
        assert_eq!(publication.entry.size, Some(3));
        assert_eq!(publication.entry.kind, EntryKind::File);
        assert_eq!(publication.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(publication.sha256, digest(b"abc"));
    }

    #[test]
    fn the_first_commit_carries_no_precondition() {
        let publication = Publication::new(&plan(1, b"x"), "file-1", "Drawing1.dxf", None::<String>);
        assert!(publication.expected_version().is_none(), "the first commit sends no precondition");
        assert!(publication.entry.etag.is_none());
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
        assert_eq!(json["fileId"], "file-1", "{json}");
        assert_eq!(json["name"], "Drawing1.dxf", "{json}");
        assert_eq!(json["sha256"], publication.sha256, "{json}");
        assert_eq!(json["version"], 7, "{json}");
        assert!(json.get("expectedVersion").is_none(), "no precondition when no etag: {json}");
        assert!(json.get("etag").is_none(), "the contract entry is mapped, not spread on the wire: {json}");
        assert!(json.get("writable").is_none(), "the contract entry is mapped, not spread on the wire: {json}");
        assert_eq!(json["notSaved"]["ACAD_PROXY_ENTITY"], 2, "{json}");
        assert_eq!(json["unsupported"]["types"]["ACAD_PROXY_ENTITY"], 2, "{json}");
        assert_eq!(json["unsupported"]["proxies"], 2, "{json}");

        let read: Publication = serde_json::from_value(json).expect("the same job reads back");
        assert_eq!(read, publication);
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
    fn a_conflict_is_the_contract_fault_and_keeps_the_copy() {
        let conflict = Answer::conflict(lists());
        assert!(conflict.keeps_copy());
        assert!(!conflict.published());
        assert_eq!(conflict.etag(), None);
        assert_eq!(conflict.fault(), Some(&Fault::Conflict));
        match conflict.event(9) {
            Event::Saved { uid: 9, entry: Err(Fault::Conflict) } => {}
            _ => panic!("a conflict is Event::Saved with Fault::Conflict"),
        }

        let saved = Answer::saved(Publication::new(&plan(8, b"x"), "file-1", "Drawing1.dxf", Some("etag-7")).saved_entry("etag-8"), lists());
        assert!(saved.published());
        assert!(!saved.keeps_copy());
        assert_eq!(saved.etag(), Some("etag-8"));
        assert_eq!(saved.entry().map(|entry| entry.etag.as_deref()), Some(Some("etag-8")));
        assert_eq!(saved.entry().map(|entry| entry.writable), Some(true));
        assert_eq!(saved.lists(), &lists());
        match saved.event(9) {
            Event::Saved { uid: 9, entry: Ok(entry) } => assert_eq!(entry.etag.as_deref(), Some("etag-8")),
            _ => panic!("a saved answer is Event::Saved with the entry"),
        }
    }

    #[test]
    fn a_refusal_carries_the_same_lists_and_warning() {
        let refused = Answer::refused("policy", lists());
        assert!(!refused.published());
        assert!(!refused.keeps_copy());
        assert_eq!(refused.etag(), None);
        assert_eq!(refused.fault(), Some(&Fault::Refused("policy".into())));
        assert_eq!(refused.lists(), &lists());
        let warning = refused.warning().expect("a refused lossy file still names its loss");
        assert!(warning.contains("ACAD_PROXY_ENTITY"), "{warning}");
        match refused.event(4) {
            Event::Saved { uid: 4, entry: Err(Fault::Refused(reason)) } => assert_eq!(reason, "policy"),
            _ => panic!("a refusal is Event::Saved with Fault::Refused"),
        }
    }
}
