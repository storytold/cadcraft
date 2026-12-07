//! The file a collaboration room publishes to the cabinet, and whether it may be published.
//!
//! The room owns the authoritative drawing (RFC-0020, surface 5). It writes that drawing as the
//! file the cabinet stores, counts **before** writing what the chosen format cannot keep, and
//! sends the bytes with the drawing's version. A non-empty `not_saved` is not a footnote: the
//! cabinet keeps the previous version, warns the user and writes the list to the audit
//! (ADR-0009). [`may_publish`] makes that decision explicit so a caller cannot publish a lossy
//! file by omission.
//!
//! The loss comes from the engine's own save path ([`loss_on_save`]): unknown object types in
//! DWG, SAT text in a DXF at 2013 or later, and the other limits of the writer. The bytes come
//! from the same reader/writer pair the application uses, so a committed file is a file CADCraft
//! can reopen, not a second serialization.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::collections::BTreeMap;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::loss_on_save;
use cadcraft_io::{SaveOptions, write_with};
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
    let drawing = session.try_doc().ok_or(CommitError::NoDrawing)?;
    let path = format.file_name();
    let not_saved = loss_on_save(session, path);
    let bytes = write_with(drawing, path, &SaveOptions::default())
        .map_err(|error| CommitError::Io { format, reason: error.to_string() })?;
    Ok(CommitPlan { version, bytes, not_saved })
}

/// Whether the cabinet may take this plan as the new version.
///
/// A file that leaves something out is not published silently: the caller keeps the previous
/// version and offers the built file as a copy, with `not_saved` shown and audited (ADR-0009).
pub fn may_publish(plan: &CommitPlan) -> bool {
    plan.not_saved.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::geom::Vec3;
    use cadcraft_doc::{Common, Drawing, EntityKind, Point, Space};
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
        assert_eq!(reopened.model, session.try_doc().unwrap().model);
    }

    #[test]
    fn an_empty_session_has_nothing_to_commit() {
        let error = plan(&Session::empty(), 1, CommitFormat::Dxf).unwrap_err();
        assert!(matches!(error, CommitError::NoDrawing));
    }

    #[test]
    fn a_lossy_plan_is_not_published() {
        let plan = CommitPlan {
            version: 1,
            bytes: vec![0],
            not_saved: [("ACAD_PROXY_ENTITY".to_string(), 1)].into(),
        };
        assert!(!may_publish(&plan), "a file that leaves an object out is not a silent publication");
        let clean = CommitPlan { not_saved: BTreeMap::new(), ..plan };
        assert!(may_publish(&clean));
    }
}
