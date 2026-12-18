//! The file a collaboration room publishes to the cabinet, and whether it may be published.
//!
//! The room owns the authoritative drawing (RFC-0020, surface 5). It writes that drawing as the
//! file the cabinet stores, counts **before** writing what the chosen format cannot keep, and
//! sends the bytes with the drawing's version. A non-empty `not_saved` is not a footnote: the
//! cabinet keeps the previous version, warns the user and writes the list to the audit
//! (ADR-0009). [`may_publish`] makes that decision explicit so a caller cannot publish a lossy
//! file by omission.
//!
//! The loss comes from the engine's own save rules: unknown object types in DWG
//! ([`not_saved_as`]), SAT text in a DXF at 2013 or later ([`loss_on_save`]), and the other
//! limits of the writer. The bytes come from the same reader/writer pair the application uses, so
//! a committed file is a file CADCraft can reopen, not a second serialization.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod cabinet;
mod commit;

pub use cabinet::{Answer, CommitLists, Publication, digest};
pub use commit::{RETRY_MS, SaveQueue, Settled, Step, Verdict};
pub use craft_cloud::{Entry, EntryKind, Error as CloudError};
pub use craft_cloud_ui::cloud::{Event, Fault};

use std::collections::BTreeMap;

use cadcraft_doc::{Drawing, Unsupported};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{loss_on_save, not_saved_as};
use cadcraft_io::{SaveOptions, Version, save_version, write_with};
use serde::{Deserialize, Serialize};

/// The file format a commit writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CommitFormat {
    /// DXF, the native path (ASCII, the drawing's version).
    Dxf,
    /// DWG through the bridge, which runs in a child process and needs a native build.
    Dwg,
}

impl CommitFormat {
    /// The file name the writer and the loss check both key on.
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Dxf => "commit.dxf",
            Self::Dwg => "commit.dwg",
        }
    }
}

/// The file a commit produced, with what the format could not keep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitPlan {
    /// The drawing's version the file was written from.
    pub version: u64,
    /// The file bytes.
    pub bytes: Vec<u8>,
    /// What the format leaves out, by object type: the cabinet warns, keeps the previous version
    /// and writes this to the audit (ADR-0009).
    pub not_saved: BTreeMap<String, usize>,
    /// What the committed drawing holds that CADCraft does not model at all (a proxy, a raw
    /// record of an unknown type, a record a damaged file lost), as the room read it.
    ///
    /// This does not block the commit: the file keeps what DXF can write, and the user is warned
    /// that the objects are shown but not editable (TASK.md §6). [`CommitPlan::warning`] is the
    /// line the user sees beside `not_saved`.
    pub unsupported: Unsupported,
}

impl CommitPlan {
    /// What the user must be told when this file is published: what CADCraft does not model and
    /// what the format leaves out. `None` when the file keeps everything and the drawing holds
    /// only modeled objects — the host shows it with the app's status line after the commit, as it
    /// shows `not_saved`, and writes both to the cabinet's audit (ADR-0009). Nothing here blocks
    /// the commit: the previous version stays the cabinet's to keep.
    pub fn warning(&self) -> Option<String> {
        self.lists().warning()
    }

    /// Both lists ADR-0009 requires, as the cabinet's save job and its answer carry them.
    pub fn lists(&self) -> CommitLists {
        CommitLists::of(self)
    }
}

/// Why a commit could not be built.
#[derive(Debug, thiserror::Error)]
pub enum CommitError {
    /// The session has no drawing (the Start tab), so there is nothing to publish.
    #[error("the session has no drawing to commit")]
    NoDrawing,
    /// The drawing could not be written in the requested format.
    #[error("the drawing could not be written as {}: {reason}", .format.file_name())]
    Io { format: CommitFormat, reason: String },
}

/// Build the file a commit would publish: the drawing of `session`, at `version`, in `format`.
///
/// The loss is counted before anything is written, so the caller can refuse the commit without
/// producing bytes; [`may_publish`] is that refusal. The session is not changed.
pub fn plan(session: &Session, version: u64, format: CommitFormat) -> Result<CommitPlan, CommitError> {
    // The file an ordinary save writes: the host drawing while the Block Editor is open, not the
    // block's objects being edited, so the bytes and the `not_saved` list describe one file.
    let drawing = session.state().map_err(|_| CommitError::NoDrawing)?.drawing();
    let path = format.file_name();
    let not_saved = match format {
        // `loss_on_save` counts on the session's active document, which is the block while the
        // Block Editor is open. A commit writes the host drawing, so count the same drawing the
        // bytes come from.
        CommitFormat::Dwg => not_saved_as(drawing, save_version(drawing).max(Version::R2004)),
        CommitFormat::Dxf => loss_on_save(session, path),
    };
    let bytes = write_with(drawing.as_ref(), path, &SaveOptions::default()).map_err(|error| CommitError::Io { format, reason: error.to_string() })?;
    Ok(CommitPlan { version, bytes, not_saved, unsupported: drawing.unsupported() })
}

/// Whether the cabinet may take this plan as the new version.
///
/// A file that leaves something out is not published silently: the caller keeps the previous
/// version and offers the built file as a copy, with `not_saved` shown and audited (ADR-0009).
pub fn may_publish(plan: &CommitPlan) -> bool {
    plan.not_saved.is_empty()
}

/// Build the file a room's checkpoint stores from its snapshot drawing.
///
/// The host takes the snapshot under the room's lock and this writes it after the lock is
/// released: the drawing is already a private clone, so a slow writer or a large file delays no
/// participant. The loss is counted on the same drawing the bytes come from, as in a commit; the
/// result is a file CADCraft reopens, not a second serialization.
pub fn plan_checkpoint(drawing: &Drawing, version: u64, format: CommitFormat) -> Result<CommitPlan, CommitError> {
    let mut session = Session::empty();
    session.docs.push(cadcraft_engine::DocState::new(drawing.clone(), "checkpoint", None));
    session.active = 0;
    plan(&session, version, format)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use cadcraft_doc::geom::Vec3;
    use cadcraft_doc::{Block, Common, Drawing, EntityKind, Point, Space, Unknown};
    use cadcraft_engine::DocState;

    fn session(drawing: Drawing) -> Session {
        let mut session = Session::empty();
        session.docs.push(DocState::new(drawing, "Drawing1", None));
        session.active = 0;
        session
    }

    fn a_point(drawing: &mut Drawing) {
        drawing.add(&Space::Model, Common::default(), EntityKind::Point(Point { p: Vec3::new(1.0, 2.0, 0.0), angle: 0.0 })).unwrap();
    }

    #[test]
    fn a_commit_writes_dxf_that_reopens_to_the_same_drawing() {
        let mut drawing = Drawing::new_metric();
        a_point(&mut drawing);
        let session = session(drawing);

        let plan = plan(&session, 7, CommitFormat::Dxf).unwrap();
        assert_eq!(plan.version, 7);
        assert!(!plan.bytes.is_empty());
        assert!(plan.not_saved.is_empty(), "a synthetic DXF keeps everything");
        assert!(may_publish(&plan));

        let reopened = cadcraft_io::read(&plan.bytes, "commit.dxf").unwrap();
        assert_eq!(reopened.model, session.doc().unwrap().model);
    }

    #[test]
    fn a_checkpoint_writes_the_snapshot_drawing_as_a_reopenable_dxf() {
        let mut drawing = Drawing::new_metric();
        a_point(&mut drawing);

        let plan = plan_checkpoint(&drawing, 9, CommitFormat::Dxf).unwrap();
        assert_eq!(plan.version, 9);
        assert!(plan.not_saved.is_empty(), "a synthetic DXF keeps everything");
        assert!(may_publish(&plan));

        let reopened = cadcraft_io::read(&plan.bytes, "checkpoint.dxf").unwrap();
        assert_eq!(reopened.model, drawing.model, "a checkpoint reopens to the room's drawing");
    }

    #[test]
    fn an_empty_session_has_nothing_to_commit() {
        let error = plan(&Session::empty(), 1, CommitFormat::Dxf).unwrap_err();
        assert!(matches!(error, CommitError::NoDrawing));
    }

    /// While the Block Editor is open, `session.doc()` is the block's drawing; an ordinary save
    /// writes the host. A commit must publish the same drawing the save writes.
    #[test]
    fn a_commit_while_the_block_editor_is_open_writes_the_host_drawing() {
        let mut drawing = Drawing::new_metric();
        a_point(&mut drawing);
        drawing.blocks.insert("DOOR".into(), Arc::new(Block::new("DOOR")));
        let mut session = session(drawing);
        session.state_mut().unwrap().open_block_editor("DOOR", true).unwrap();

        // Draw in the editor: this point belongs to the block being edited, not to the host file.
        let editor = session.doc_mut().unwrap();
        editor.add(&Space::Model, Common::default(), EntityKind::Point(Point { p: Vec3::new(9.0, 0.0, 0.0), angle: 0.0 })).unwrap();

        let plan = plan(&session, 3, CommitFormat::Dxf).unwrap();
        let reopened = cadcraft_io::read(&plan.bytes, "commit.dxf").unwrap();
        assert_eq!(reopened.model, session.state().unwrap().drawing().model, "the host drawing, not the editor's");
    }

    /// The DWG loss list counts the drawing the commit writes: the host while the Block Editor is
    /// open, not the block's drawing being edited.
    ///
    /// The DWG bridge is a native build: on wasm32 and FreeBSD aarch64 there is none, so the
    /// writer fails before a loss list exists. Gated the way `crates/io` gates its DWG tests.
    #[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
    #[test]
    fn a_dwg_commit_counts_the_host_drawing_while_the_block_editor_is_open() {
        cadcraft_io::dwg_worker::allow_in_process();
        let mut drawing = Drawing::new_metric();
        drawing
            .add(
                &Space::Model,
                Common::default(),
                EntityKind::Unknown(Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: Vec::new() }),
            )
            .unwrap();
        drawing.blocks.insert("DOOR".into(), Arc::new(Block::new("DOOR")));
        let mut session = session(drawing);
        session.state_mut().unwrap().open_block_editor("DOOR", true).unwrap();

        // The host holds an object the DWG writer drops; the editor drawing is clean. The plan must
        // name the host object and refuse the publication instead of dropping it silently.
        let plan = plan(&session, 4, CommitFormat::Dwg).unwrap();
        assert!(!plan.bytes.is_empty());
        assert_eq!(plan.not_saved.get("ACAD_PROXY_ENTITY").copied(), Some(1), "counted from the host drawing: {:?}", plan.not_saved);
        assert!(!may_publish(&plan), "a file that drops a host object is not published silently");
    }

    /// Where the DWG bridge is unavailable, a DWG commit reports the failure rather than panicking
    /// on a plan that was never built.
    #[cfg(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))]
    #[test]
    fn a_dwg_commit_reports_the_missing_bridge() {
        let mut drawing = Drawing::new_metric();
        a_point(&mut drawing);
        let session = session(drawing);

        let error = plan(&session, 4, CommitFormat::Dwg).unwrap_err();
        assert!(matches!(error, CommitError::Io { format: CommitFormat::Dwg, .. }), "{error:?}");
    }

    #[test]
    fn a_lossy_plan_is_not_published() {
        let plan =
            CommitPlan { version: 1, bytes: vec![0], not_saved: [("ACAD_PROXY_ENTITY".to_string(), 1)].into(), unsupported: Unsupported::default() };
        assert!(!may_publish(&plan), "a file that leaves an object out is not a silent publication");
        let clean = CommitPlan { not_saved: BTreeMap::new(), ..plan };
        assert!(may_publish(&clean));
    }

    /// The commit result names the objects CADCraft does not model without refusing the file: a
    /// DXF keeps their raw records, so the warning is for the user, not a reason to withhold bytes.
    #[test]
    fn a_drawing_with_a_raw_record_commits_and_says_what_it_cannot_edit() {
        let mut drawing = Drawing::new_metric();
        a_point(&mut drawing);
        drawing
            .add(
                &Space::Model,
                Common::default(),
                EntityKind::Unknown(Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: Vec::new() }),
            )
            .unwrap();
        let plan = plan(&session(drawing), 3, CommitFormat::Dxf).unwrap();

        assert_eq!(plan.unsupported.types.get("ACAD_PROXY_ENTITY").copied(), Some(1));
        assert!(plan.unsupported.proxies >= 1, "{:?}", plan.unsupported);
        assert!(may_publish(&plan), "the DXF writes the raw record back: the warning does not block the commit");
        let warning = plan.warning().expect("the user is warned about the unmodeled object");
        assert!(warning.contains("ACAD_PROXY_ENTITY"), "{warning}");
    }
}
