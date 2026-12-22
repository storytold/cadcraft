//! A commit says what the drawing holds that CADCraft does not model (TASK.md §6).
//!
//! The fixture is a file of another program: a line CADCraft models and a proxy entity it keeps as
//! a raw record. A room opens on it and a commit plans from the room's drawing; the plan names the
//! proxy and does not refuse the file, because a DXF writes the raw record back.

use cadcraft_collab_commit::{CommitFormat, may_publish, plan};
use cadcraft_collab_server::{Peer, Room};
use cadcraft_doc::Space;
use cadcraft_engine::{DocState, Session};

/// ASCII DXF from one `code value` group per line.
fn dxf(groups: &str) -> Vec<u8> {
    let mut out = String::new();
    for group in groups.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let (code, value) = group.split_once(' ').unwrap_or((group, ""));
        out.push_str(&format!("{code}\n{value}\n"));
    }
    out.into_bytes()
}

/// A LINE and an `ACAD_PROXY_ENTITY`: another program's object, which the reader keeps raw.
const PROXY: &str = "
    0 SECTION
    2 HEADER
    9 $ACADVER
    1 AC1015
    0 ENDSEC
    0 SECTION
    2 ENTITIES
    0 LINE
    5 10
    8 0
    10 0
    20 0
    11 5
    21 5
    0 ACAD_PROXY_ENTITY
    5 11
    8 0
    100 AcDbEntity
    100 AcDbProxyEntity
    0 ENDSEC
    0 EOF
";

fn session(drawing: cadcraft_doc::Drawing) -> Session {
    let mut session = Session::empty();
    session.docs.push(DocState::new(drawing, "plan.dxf", None));
    session.active = 0;
    session
}

/// A room that runs no command: the fixture is only read, joined and committed here.
fn no_command(_drawing: &mut cadcraft_doc::Drawing, _payload: &str) -> Result<Vec<cadcraft_collab::Change>, String> {
    Ok(Vec::new())
}

#[test]
fn a_commit_reports_the_objects_cadcraft_does_not_model_without_refusing_the_file() {
    let drawing = cadcraft_io::read_dxf(&dxf(PROXY)).expect("the fixture is a DXF CADCraft reads");
    assert!(drawing.space(&Space::Model).is_some_and(|space| !space.is_empty()), "the line is placed");

    // The reader keeps the proxy as a raw record; the room reports it as one.
    let room = Room::new(drawing.clone(), no_command);
    let unsupported = room.unsupported();
    assert_eq!(unsupported.types.get("ACAD_PROXY_ENTITY").copied(), Some(1), "{unsupported:?}");
    assert!(unsupported.proxies >= 1, "a proxy entity is named as a proxy: {unsupported:?}");

    // A join carries the same list: the newcomer is warned before it edits anything.
    let mut room = Room::new(drawing, no_command);
    let snapshot = room.join(Peer::new("ann", "w1", cadcraft_collab_client::Role::Editor));
    assert_eq!(snapshot.drawing.unsupported().types, unsupported.types);

    let plan = plan(&session(snapshot.drawing), 5, CommitFormat::Dxf).expect("the commit builds");
    assert_eq!(plan.unsupported.types.get("ACAD_PROXY_ENTITY").copied(), Some(1), "{:?}", plan.unsupported);
    assert!(may_publish(&plan), "the DXF writes the raw record back, so the warning is not a refusal");
    let warning = plan.warning().expect("the user is told what cannot be edited");
    assert!(warning.contains("ACAD_PROXY_ENTITY"), "{warning}");
}
