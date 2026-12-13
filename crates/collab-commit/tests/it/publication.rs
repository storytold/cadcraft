//! The cabinet's save job and its answer carry both lists ADR-0009 requires.
//!
//! `notSaved` is what the format leaves out, `unsupported` is what the drawing holds that CADCraft
//! does not model. The cabinet writes both to the audit and shows them to the user before it takes
//! a new version; a refusal carries the same lists back, so a loss is named even when nothing is
//! published. `may_publish` and the file bytes are not changed by the transport.

use cadcraft_collab_commit::{Answer, CommitFormat, Publication, digest, may_publish, plan};
use cadcraft_doc::geom::Vec3;
use cadcraft_doc::{Common, Drawing, EntityKind, Point, Space, Unknown};
use cadcraft_engine::{DocState, Session};

fn session(drawing: Drawing) -> Session {
    let mut session = Session::empty();
    session.docs.push(DocState::new(drawing, "Drawing1", None));
    session.active = 0;
    session
}

/// A drawing of another program: a modeled point and a proxy the reader keeps as a raw record.
fn drawing_with_a_proxy() -> Drawing {
    let mut drawing = Drawing::new_metric();
    drawing.add(&Space::Model, Common::default(), EntityKind::Point(Point { p: Vec3::new(1.0, 2.0, 0.0), angle: 0.0 })).unwrap();
    drawing
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Unknown(Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: Vec::new() }),
        )
        .unwrap();
    drawing
}

#[test]
fn a_publication_and_a_refusal_name_both_lists() {
    let mut plan = plan(&session(drawing_with_a_proxy()), 5, CommitFormat::Dxf).expect("the commit builds");
    assert!(plan.not_saved.is_empty(), "the DXF writes the raw record back: {:?}", plan.not_saved);
    assert_eq!(plan.unsupported.types.get("ACAD_PROXY_ENTITY").copied(), Some(1), "{:?}", plan.unsupported);
    assert!(may_publish(&plan), "the DXF keeps everything, so the warning does not refuse the file");

    // A format loss the cabinet must audit too (a DWG commit of such a plan drops the object):
    // attach it to the same plan so both lists travel together.
    plan.not_saved.insert("MLINE".into(), 3);
    assert!(!may_publish(&plan), "a plan that leaves an object out is not published silently");

    let publication = Publication::new(&plan, "file-1", "Drawing1.dxf", None::<String>);
    assert_eq!(publication.bytes, plan.bytes, "the job names the plan's own bytes");
    assert_eq!(publication.sha256, digest(&plan.bytes), "the digest is the plan's bytes");
    assert_eq!(publication.version, 5);
    assert_eq!(publication.lists.not_saved.get("MLINE").copied(), Some(3));
    assert_eq!(publication.lists.unsupported.types.get("ACAD_PROXY_ENTITY").copied(), Some(1));
    assert_eq!(publication.warning(), plan.warning(), "the job says what the plan says");

    // The host puts the same job on the wire: both lists are named there, not folded into a flag.
    let json = serde_json::to_value(&publication).expect("a save job is JSON");
    assert_eq!(json["notSaved"]["MLINE"], 3, "{json}");
    assert_eq!(json["unsupported"]["types"]["ACAD_PROXY_ENTITY"], 1, "{json}");
    assert_eq!(json["unsupported"]["proxies"], 1, "{json}");

    // A cabinet refusal carries the lists back: the user sees what the refused file would lose.
    let refused = Answer::refused("the cabinet published nothing", publication.lists.clone());
    assert!(!refused.published());
    assert!(!refused.keeps_copy());
    assert_eq!(refused.lists(), &publication.lists);
    let warning = refused.warning().expect("the refusal names the loss");
    assert!(warning.contains("MLINE"), "{warning}");
    assert!(warning.contains("ACAD_PROXY_ENTITY"), "{warning}");
}

#[test]
fn a_clean_file_carries_no_lists_and_may_be_published() {
    let mut drawing = Drawing::new_metric();
    drawing.add(&Space::Model, Common::default(), EntityKind::Point(Point { p: Vec3::ZERO, angle: 0.0 })).unwrap();
    let plan = plan(&session(drawing), 1, CommitFormat::Dxf).expect("the commit builds");
    assert!(plan.not_saved.is_empty());
    assert!(plan.unsupported.is_empty());
    assert!(may_publish(&plan));

    let publication = Publication::new(&plan, "file-1", "Drawing1.dxf", None::<String>);
    assert!(publication.lists.is_empty());
    assert!(publication.warning().is_none());
    let json = serde_json::to_value(&publication).expect("a save job is JSON");
    assert!(json.get("notSaved").is_none(), "an empty list is not sent: {json}");
    assert!(json.get("unsupported").is_none(), "an empty list is not sent: {json}");

    let saved = Answer::saved("etag-1", publication.lists.clone());
    assert!(saved.published());
    assert!(saved.lists().is_empty());
    assert!(saved.warning().is_none());
}
