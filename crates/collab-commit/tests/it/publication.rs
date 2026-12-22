//! The cabinet's save job and its answer carry both lists ADR-0009 requires.
//!
//! `notSaved` is what the format leaves out, `unsupported` is what the drawing holds that CADCraft
//! does not model. The cabinet writes both to the audit and shows them to the user before it takes
//! a new version; a refusal carries the same lists back, so a loss is named even when nothing is
//! published. `may_publish` and the file bytes are not changed by the transport.

use cadcraft_collab_commit::{Answer, CommitFormat, Event, Fault, Publication, digest, may_publish, plan};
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

/// A commit plan of another program's drawing with a format loss attached, so both ADR-0009
/// lists travel together, wrapped in a save job with the previous commit's etag.
fn lossy_publication() -> Publication {
    let mut plan = plan(&session(drawing_with_a_proxy()), 5, CommitFormat::Dxf).expect("the commit builds");
    assert!(plan.not_saved.is_empty(), "the DXF writes the raw record back: {:?}", plan.not_saved);
    assert_eq!(plan.unsupported.types.get("ACAD_PROXY_ENTITY").copied(), Some(1), "{:?}", plan.unsupported);
    assert!(may_publish(&plan), "the DXF keeps everything, so the warning does not refuse the file");

    // A format loss the cabinet must audit too (a DWG commit of such a plan drops the object):
    // attach it to the same plan so both lists travel together.
    plan.not_saved.insert("MLINE".into(), 3);
    assert!(!may_publish(&plan), "a plan that leaves an object out is not published silently");
    Publication::new(&plan, "file-1", "Drawing1.dxf", Some("etag-4"))
}

#[test]
fn a_publication_names_the_file_and_both_lists_on_the_wire() {
    let mut plan = plan(&session(drawing_with_a_proxy()), 5, CommitFormat::Dxf).expect("the commit builds");
    plan.not_saved.insert("MLINE".into(), 3);
    let publication = lossy_publication();
    assert_eq!(publication.bytes, plan.bytes, "the job names the plan's own bytes");
    assert_eq!(publication.sha256, digest(&publication.bytes), "the digest is the job's bytes");
    assert_eq!(publication.version, 5);
    assert_eq!(publication.entry.id, "file-1", "the job carries the craft_cloud Entry");
    assert_eq!(publication.entry.name, "Drawing1.dxf");
    assert_eq!(publication.expected_version(), Some("etag-4"), "expectedVersion is the previous commit's Entry::etag");
    assert_eq!(publication.entry.etag.as_deref(), Some("etag-4"));
    assert_eq!(publication.lists.not_saved.get("MLINE").copied(), Some(3));
    assert_eq!(publication.lists.unsupported.types.get("ACAD_PROXY_ENTITY").copied(), Some(1));
    assert_eq!(publication.warning(), plan.warning(), "the job says what the plan says");

    // The host puts the same job on the wire: both lists are named there, not folded into a flag,
    // and the wire fields are still the cabinet's own (no second protocol, no Entry fields leaked).
    let json = serde_json::to_value(&publication).expect("a save job is JSON");
    assert_eq!(json["fileId"], "file-1", "{json}");
    assert_eq!(json["name"], "Drawing1.dxf", "{json}");
    assert_eq!(json["expectedVersion"], "etag-4", "{json}");
    assert_eq!(json["notSaved"]["MLINE"], 3, "{json}");
    assert_eq!(json["unsupported"]["types"]["ACAD_PROXY_ENTITY"], 1, "{json}");
    assert_eq!(json["unsupported"]["proxies"], 1, "{json}");
    assert!(json.get("etag").is_none(), "the Entry vocabulary is mapped, not put on the wire: {json}");
    assert!(json.get("writable").is_none(), "the Entry vocabulary is mapped, not put on the wire: {json}");
    let read: Publication = serde_json::from_value(json).expect("the host can read the same job");
    assert_eq!(read, publication);
}

#[test]
fn a_refusal_carries_the_same_lists_and_warning() {
    let publication = lossy_publication();
    // A cabinet refusal carries the lists back as the contract's Fault:
    // the user sees what the refused file would lose.
    let refused = Answer::refused("the cabinet published nothing", publication.lists.clone());
    assert!(!refused.published());
    assert!(!refused.keeps_copy());
    assert_eq!(refused.lists(), &publication.lists);
    assert_eq!(refused.fault(), Some(&Fault::Refused("the cabinet published nothing".into())));
    let warning = refused.warning().expect("the refusal names the loss");
    assert!(warning.contains("MLINE"), "{warning}");
    assert!(warning.contains("ACAD_PROXY_ENTITY"), "{warning}");
    match refused.event(7) {
        Event::Saved { uid: 7, entry: Err(Fault::Refused(reason)) } => assert!(reason.contains("published nothing")),
        _ => panic!("a refusal is Event::Saved with Fault::Refused"),
    }
}

/// A 409 is the contract's `Fault::Conflict`: the built bytes stay a copy for the user.
#[test]
fn a_conflict_is_the_contract_fault_and_keeps_the_copy() {
    let mut plan = plan(&session(drawing_with_a_proxy()), 5, CommitFormat::Dxf).expect("the commit builds");
    plan.not_saved.insert("MLINE".into(), 3);
    let publication = Publication::new(&plan, "file-1", "Drawing1.dxf", Some("etag-4"));
    let conflict = Answer::conflict(publication.lists.clone());
    assert!(conflict.keeps_copy());
    assert!(!conflict.published());
    assert_eq!(conflict.fault(), Some(&Fault::Conflict));
    assert_eq!(conflict.etag(), None);
    assert_eq!(conflict.lists(), &publication.lists, "a conflict carries the same lists");
    assert!(conflict.warning().is_some_and(|warning| warning.contains("MLINE")));
    match conflict.event(7) {
        Event::Saved { uid: 7, entry: Err(Fault::Conflict) } => {}
        _ => panic!("a conflict is Event::Saved with Fault::Conflict"),
    }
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

    let saved = Answer::saved(publication.saved_entry("etag-1"), publication.lists.clone());
    assert!(saved.published());
    assert!(saved.lists().is_empty());
    assert!(saved.warning().is_none());
    assert_eq!(saved.etag(), Some("etag-1"));
    match saved.event(3) {
        Event::Saved { uid: 3, entry: Ok(entry) } => {
            assert_eq!(entry.etag.as_deref(), Some("etag-1"));
            assert!(entry.writable, "the accepted entry is writable");
        }
        _ => panic!("a saved answer is Event::Saved with the entry"),
    }
}
