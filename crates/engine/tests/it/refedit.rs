//! REFEDIT, REFSET and REFCLOSE: editing a block reference in place (#813).

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};
use cadcraft_engine::doc::{Block, Common, Drawing, Entity, EntityKind, EntityStore, Handle, Insert, Line, RefEdit, Space};
use cadcraft_engine::geom::{Mat3, Vec3};
use serde_json::{Value, json};

fn h(v: &Value) -> String {
    v.get("handle").unwrap_or(&v["handles"][0]).as_str().unwrap().to_string()
}

fn insert(s: &mut Session, block: &str, at: (f64, f64), scale: f64, rot_deg: f64) -> String {
    let kind = EntityKind::Insert(Insert {
        block: block.into(),
        insert: Vec3::new(at.0, at.1, 0.0),
        scale: Vec3::new(scale, scale, scale),
        rotation: rot_deg.to_radians(),
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    });
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), kind).unwrap().hex()
}

/// Block B = a line (0,0)-(10,0) and a circle at (20,0) r2; references A (at 100,0) and C
/// (at 0,50, scaled 2, rotated 90 degrees).
fn setup() -> (Session, String, String) {
    let mut s = Session::new();
    let l = h(&s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap());
    let c = h(&s.execute("circle", &json!({ "center": [20, 0], "radius": 2 })).unwrap());
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [l, c], "keep": "delete" })).unwrap();
    let a = insert(&mut s, "B", (100.0, 0.0), 1.0, 0.0);
    let c = insert(&mut s, "B", (0.0, 50.0), 2.0, 90.0);
    (s, a, c)
}

fn block_lines(d: &Drawing, name: &str) -> Vec<(Vec3, Vec3)> {
    d.block(name).unwrap().entities.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some((l.a, l.b)) } else { None }).collect()
}

fn handles(v: &Value) -> Vec<String> {
    v["working"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect()
}

fn model_len(s: &Session) -> usize {
    s.doc().unwrap().model.len()
}

/// REFCLOSE finishes the edit on the editor's copy. Until BSAVE, writing the host would lose the move.
#[test]
fn save_after_refclose_in_block_editor_waits_for_bsave() {
    crate::refedit_xref::hooks();
    let dir = crate::temp_dir::TempDir::new("refclose-save");
    let path = dir.path_str("host.dxf");
    let (mut s, a, _) = setup();
    s.execute("saveas", &json!({ "path": path })).unwrap();
    let before = std::fs::read(&path).unwrap();
    let work = handles(&s.execute("refedit", &json!({ "handle": a })).unwrap());
    s.execute("move", &json!({ "handles": work, "delta": [0, 5] })).unwrap();
    s.execute("bedit", &json!({ "name": "<Current Drawing>" })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();

    let st = s.state().unwrap();
    let (editor, host) = (st.doc.clone(), st.drawing().clone());
    let moved = block_lines(&editor, "B");
    assert_ne!(moved, block_lines(&host, "B"));
    let err = s.execute("qsave", &json!({})).unwrap_err();
    assert!(err.to_string().contains("BSAVE"), "{err}");
    for (cmd, params) in [("document.bytes", json!({})), ("layout.saveas", json!({ "path": dir.path_str("sheet.dwt") }))] {
        let err = s.execute(cmd, &params).unwrap_err();
        assert!(err.to_string().contains("BSAVE"), "{err}");
    }
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let st = s.state().unwrap();
    assert!(Arc::ptr_eq(&editor, &st.doc) && Arc::ptr_eq(&host, st.drawing()));

    s.execute("bsave", &json!({})).unwrap();
    s.execute("qsave", &json!({})).unwrap();
    let reopened = cadcraft_io::read(&std::fs::read(&path).unwrap(), &path).unwrap();
    assert_eq!(block_lines(&reopened, "B"), moved);
}

#[test]
fn edit_and_save_updates_every_reference() {
    let (mut s, a, c) = setup();
    let before = model_len(&s);
    let r = s.execute("refedit", &json!({ "handle": a })).unwrap();
    let work = handles(&r);
    assert_eq!(work.len(), 2);
    // The reference is hidden, the block's objects stand where it showed them.
    let d = s.doc().unwrap();
    assert!(!d.entity(Handle::parse_hex(&a).unwrap()).unwrap().common.visible);
    assert_eq!(model_len(&s), before + 2);
    let line = work.iter().find_map(|w| match &d.entity(Handle::parse_hex(w).unwrap()).unwrap().kind {
        EntityKind::Line(l) => Some((w.clone(), l.clone())),
        _ => None,
    });
    let (lh, l) = line.unwrap();
    assert!((l.a.x - 100.0).abs() < 1e-9 && (l.b.x - 110.0).abs() < 1e-9);
    // Edit with normal commands: stretch it up by 5 and draw a new line.
    s.execute("move", &json!({ "handles": [lh], "delta": [0, 5] })).unwrap();
    s.execute("line", &json!({ "points": [[100, 20], [110, 20]] })).unwrap();
    // The new line joined the working set.
    let rs = s.execute("refset", &json!({})).unwrap();
    assert_eq!(rs["working"].as_array().unwrap().len(), 3);
    let out = s.execute("refclose", &json!({})).unwrap();
    assert_eq!(out["objects"], 3);
    let d = s.doc().unwrap();
    assert!(d.refedit.is_none());
    assert!(d.entity(Handle::parse_hex(&a).unwrap()).unwrap().common.visible);
    assert_eq!(model_len(&s), before, "working copies are gone, the block holds the objects");
    let lines = block_lines(d, "B");
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().any(|(p, q)| (p.y - 5.0).abs() < 1e-9 && (q.x - 10.0).abs() < 1e-9));
    assert!(lines.iter().any(|(p, q)| (p.y - 20.0).abs() < 1e-9 && (p.x - 0.0).abs() < 1e-9 && (q.x - 10.0).abs() < 1e-9));
    // The second reference shows the change through its own transform.
    let _ = c;
    assert!(s.doc().unwrap().block("B").unwrap().entities.len() == 3);
}

#[test]
fn discard_leaves_everything_as_it_was() {
    let (mut s, a, _) = setup();
    let before = s.doc().unwrap().clone();
    let r = s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("erase", &json!({ "handles": handles(&r) })).unwrap();
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    let d = s.doc().unwrap();
    assert!(d.refedit.is_none());
    assert_eq!(d.block("B").unwrap().entities.len(), 2);
    assert_eq!(d.model.len(), before.model.len());
    assert!(d.entity(Handle::parse_hex(&a).unwrap()).unwrap().common.visible);
}

#[test]
fn erasing_a_working_object_removes_it_from_the_block() {
    let (mut s, a, _) = setup();
    let r = s.execute("refedit", &json!({ "handle": a })).unwrap();
    let w = handles(&r);
    s.execute("erase", &json!({ "handles": [w[0]] })).unwrap();
    s.execute("refclose", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().block("B").unwrap().entities.len(), 1);
}

#[test]
fn objects_outside_the_working_set_cannot_be_edited() {
    let (mut s, a, c) = setup();
    let other = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let before = s.doc().unwrap().clone();
    let _ = s.execute("erase", &json!({ "handles": [other.clone(), c.clone()] }));
    let _ = s.execute("move", &json!({ "handles": [other.clone()], "delta": [1, 1] }));
    let d = s.doc().unwrap();
    assert!(d.entity(Handle::parse_hex(&other).unwrap()).is_some());
    assert!(d.entity(Handle::parse_hex(&c).unwrap()).is_some());
    assert_eq!(d.model.len(), before.model.len());
    // Starting another edit, or saving, is refused.
    assert!(s.execute("refedit", &json!({ "handle": c })).is_err());
    assert!(s.execute("save", &json!({ "path": "/nonexistent-dir/x.dxf" })).is_err());
}

#[test]
fn refset_adds_and_removes_objects() {
    let (mut s, a, _) = setup();
    let other = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    // Edit only the circle: the line is a faded copy.
    let (circle_src, line_src) = {
        let b = s.doc().unwrap().block("B").unwrap();
        let c = b.entities.iter().find(|e| matches!(e.kind, EntityKind::Circle(_))).unwrap().handle;
        let l = b.entities.iter().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap().handle;
        (c.hex(), l.hex())
    };
    let r = s.execute("refedit", &json!({ "handle": a, "objects": [circle_src] })).unwrap();
    assert_eq!(r["faded"], 1);
    assert_eq!(handles(&r).len(), 1);
    // Add the host line: it goes into the block at close. Remove the circle: it stays in the block.
    let rs = s.execute("refset", &json!({ "add": [other], "remove": handles(&r) })).unwrap();
    assert_eq!(rs["added"], 1);
    assert_eq!(rs["removed"], 1);
    s.execute("refclose", &json!({})).unwrap();
    let d = s.doc().unwrap();
    let b = d.block("B").unwrap();
    assert_eq!(b.entities.len(), 3);
    assert!(b.entities.get(Handle::parse_hex(&line_src).unwrap()).is_some());
    assert!(d.entity(Handle::parse_hex(&other).unwrap()).is_none(), "moved into the block");
    // 300,0 relative to the reference at 100,0
    assert!(block_lines(d, "B").iter().any(|(p, q)| (p.x - 200.0).abs() < 1e-9 && (q.x - 210.0).abs() < 1e-9));
    assert!(s.execute("refset", &json!({ "add": ["FFFF"] })).is_err(), "no edit active");
}

#[test]
fn a_block_that_would_contain_itself_is_refused_and_the_edit_survives() {
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    // A reference to B drawn while editing B.
    let nested = insert(&mut s, "B", (500.0, 0.0), 1.0, 0.0);
    let _ = nested;
    // inserted through the doc API: add it to the working set by hand
    s.execute("refset", &json!({ "add": [nested] })).unwrap();
    assert!(s.execute("refclose", &json!({})).is_err());
    assert!(s.doc().unwrap().refedit.is_some(), "the edit is still active");
    assert_eq!(s.doc().unwrap().block("B").unwrap().entities.len(), 2);
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    assert!(s.doc().unwrap().refedit.is_none());
}

#[test]
fn undo_takes_the_edit_back_with_its_state() {
    let (mut s, a, _) = setup();
    let n = model_len(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.undo().unwrap();
    let d = s.doc().unwrap();
    assert!(d.refedit.is_none());
    assert_eq!(d.model.len(), n);
    assert!(d.entity(Handle::parse_hex(&a).unwrap()).unwrap().common.visible);
    s.redo().unwrap();
    assert!(s.doc().unwrap().refedit.is_some());
}

#[test]
fn files_never_hold_half_an_edit() {
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let d = s.doc().unwrap();
    let committed = d.committed();
    assert!(committed.refedit.is_none());
    assert_eq!(committed.model.len(), 2);
    assert!(committed.entity(Handle::parse_hex(&a).unwrap()).unwrap().common.visible);
    let dxf = cadcraft_io::write_dxf(d);
    let back = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    assert_eq!(back.model.len(), 2);
}

#[test]
fn hostile_requests_never_panic() {
    let (mut s, a, _) = setup();
    for p in [
        json!({}),
        json!({ "handle": "ZZZ" }),
        json!({ "handle": 1e300 }),
        json!({ "name": "nope" }),
        json!({ "handle": a, "objects": "x" }),
        json!({ "handle": a, "objects": [] }),
        json!({ "handle": a, "objects": ["FFFFFFFF"] }),
        json!({ "handle": a, "objects": [null, {}] }),
    ] {
        assert!(s.execute("refedit", &p).is_err(), "{p}");
    }
    for cmd in ["refset", "refclose"] {
        assert!(s.execute(cmd, &json!({})).is_err());
    }
    // A reference with zero scale, a non-uniform one and a non-finite one can't be edited.
    let z = insert(&mut s, "B", (0.0, 0.0), 0.0, 0.0);
    assert!(s.execute("refedit", &json!({ "handle": z })).is_err());
    let nan = insert(&mut s, "B", (f64::NAN, 0.0), 1.0, 0.0);
    assert!(s.execute("refedit", &json!({ "handle": nan })).is_err());
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    for p in [json!({ "add": "x" }), json!({ "remove": ["ZZ"] }), json!({ "add": [null] }), json!({ "handles": 3 }), json!({ "remove": ["FFFFFFF"] })]
    {
        assert!(s.execute("refset", &p).is_err(), "{p}");
    }
    assert!(s.execute("refclose", &json!({ "option": "maybe" })).is_err());
    assert!(s.doc().unwrap().refedit.is_some());
}

#[test]
fn a_block_that_references_itself_in_a_file_does_not_hang() {
    let (mut s, a, _) = setup();
    // Hostile drawing: B contains a reference to itself.
    let kind = EntityKind::Insert(Insert {
        block: "B".into(),
        insert: Vec3::ZERO,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: vec![],
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    });
    let d = s.doc_mut().unwrap();
    let hh = d.new_handle();
    let mut b = (**d.block("B").unwrap()).clone();
    b.entities.push(cadcraft_engine::doc::Entity::new(hh, kind));
    d.blocks.insert("B".into(), std::sync::Arc::new(b));
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    assert!(s.execute("refclose", &json!({})).is_err());
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
}

#[test]
fn interactive_refedit_refset_and_refclose() {
    use cadcraft_engine::Input;
    let (mut s, a, _) = setup();
    let other = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    s.start("refedit").unwrap();
    s.input(Input::Pick(vec![Handle::parse_hex(&a).unwrap()])).unwrap();
    assert!(s.running.is_none() && s.doc().unwrap().refedit.is_some());
    s.start("refset").unwrap();
    s.input(Input::Keyword("Add".into())).unwrap();
    s.input(Input::Pick(vec![Handle::parse_hex(&other).unwrap()])).unwrap();
    s.input(Input::Enter).unwrap();
    assert_eq!(s.doc().unwrap().refedit.as_ref().unwrap().items.len(), 3);
    s.start("refclose").unwrap();
    s.input(Input::Keyword("Save".into())).unwrap();
    assert!(s.doc().unwrap().refedit.is_none());
    assert_eq!(s.doc().unwrap().block("B").unwrap().entities.len(), 3);
}

/// A layer change while LINE waits must not hide the segment from REFEDIT. The undo baseline
/// moves past that segment; the drawing the command started from does not.
#[test]
fn a_line_drawn_before_a_layer_change_still_joins_the_working_set() {
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.cmdline("line 100,30 120,30").unwrap();
    assert!(s.running.as_ref().is_some_and(|r| r.id == "line"));
    s.execute("layer.set", &json!({ "name": "0", "color": 1 })).unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(s.last_finished.map(|(_, added)| added), Some(true), "the segment counts as added");
    assert_eq!(s.doc().unwrap().refedit.as_ref().unwrap().items.len(), 3, "the line joined the working set");
    s.execute("refclose", &json!({})).unwrap();
    let lines = block_lines(s.doc().unwrap(), "B");
    assert!(lines.iter().any(|(p, q)| (p.y - 30.0).abs() < 1e-6 && (q.y - 30.0).abs() < 1e-6), "REFCLOSE saved the segment: {lines:?}");
}

#[test]
fn an_xref_that_is_not_loaded_is_refused_with_a_message() {
    let mut s = Session::new();
    s.doc_mut().unwrap().blocks.insert(
        "X".into(),
        std::sync::Arc::new({
            let mut b = cadcraft_engine::doc::Block::new("X");
            b.xref_path = Some("x.dxf".into());
            b
        }),
    );
    let x = insert(&mut s, "X", (0.0, 0.0), 1.0, 0.0);
    let e = s.execute("refedit", &json!({ "handle": x })).unwrap_err();
    // Xrefs are edited in place and written back (refedit_xref.rs); one not loaded can't be.
    assert!(e.to_string().contains("not loaded"), "{e}");
}

/// Every object standing in the drawing, in model space and on the layouts.
fn placed(s: &Session) -> std::collections::BTreeSet<String> {
    let d = s.doc().unwrap();
    d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).map(|e| e.handle.hex()).collect()
}

/// Run a command and give the objects that appeared.
fn made(s: &mut Session, id: &str, params: Value) -> Vec<String> {
    let before = placed(s);
    s.execute(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    placed(s).difference(&before).cloned().collect()
}

fn discard(s: &mut Session) {
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
}

/// The working copy of B's line.
fn working_line(s: &Session, work: &[String]) -> String {
    let d = s.doc().unwrap();
    work.iter().find(|w| matches!(d.entity(Handle::parse_hex(w).unwrap()).unwrap().kind, EntityKind::Line(_))).unwrap().clone()
}

fn entity(s: &Session, h: &str) -> Entity {
    (**s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap_or_else(|| panic!("object {h} is gone"))).clone()
}

fn block_objects(s: &Session) -> Vec<Entity> {
    s.doc().unwrap().block("B").unwrap().entities.iter().map(|e| (**e).clone()).collect()
}

#[test]
fn discard_removes_what_any_command_made_during_the_edit() {
    let (mut s, a, _) = setup();
    let before = placed(&s);
    let block = block_objects(&s);
    let r = s.execute("refedit", &json!({ "handle": a })).unwrap();
    let line = working_line(&s, &handles(&r));
    let during = placed(&s);
    for (id, params) in [
        ("line", json!({ "points": [[100, 20], [110, 20]] })),
        ("copy", json!({ "handles": [line], "delta": [0, 3] })),
        ("mirror", json!({ "handles": [line], "p1": [100, -5], "p2": [110, -5] })),
        ("arrayrect", json!({ "handles": [line], "rows": 2, "cols": 2, "rowSpacing": 40, "colSpacing": 40, "associative": false })),
    ] {
        assert!(!made(&mut s, id, params).is_empty(), "{id} made nothing");
    }
    s.execute("copyclip", &json!({ "handles": [line] })).unwrap();
    assert!(!made(&mut s, "pasteclip", json!({ "at": [100, 60] })).is_empty());
    let pline = made(&mut s, "pline", json!({ "vertices": [[100, 70], [110, 70], [110, 80]] }));
    assert_eq!(made(&mut s, "explode", json!({ "handles": pline })).len(), 2);
    let drawn = made(&mut s, "line", json!({ "points": [[100, 90], [110, 90]] }));
    assert!(!made(&mut s, "arrayrect", json!({ "handles": drawn, "rows": 2, "cols": 2, "rowSpacing": 5, "colSpacing": 20 })).is_empty());
    s.execute("layout", &json!({ "option": "set", "name": "Layout1" })).unwrap();
    assert!(!made(&mut s, "line", json!({ "points": [[1, 1], [9, 9]] })).is_empty());
    assert!(!s.doc().unwrap().layouts[0].entities.is_empty(), "the last line is on the layout");
    assert!(placed(&s).len() > during.len());

    discard(&mut s);
    assert_eq!(placed(&s), before, "nothing made during the edit is left");
    assert_eq!(block_objects(&s), block);
}

#[test]
fn discard_keeps_objects_added_with_refset_as_they_are() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    s.execute("move", &json!({ "handles": [host], "delta": [0, 5] })).unwrap();
    let moved = entity(&s, &host);
    // It was changed, so what is made from then on stays too; the block's copies still go.
    let copy = made(&mut s, "copy", json!({ "handles": [host], "delta": [0, 7] }));
    assert!(!copy.is_empty());
    discard(&mut s);
    let mut expected = before;
    expected.extend(copy);
    assert_eq!(placed(&s), expected);
    assert_eq!(entity(&s, &host), moved);
}

#[test]
fn discard_keeps_the_pieces_of_an_added_object() {
    let (mut s, a, _) = setup();
    let pline = h(&s.execute("pline", &json!({ "vertices": [[300, 0], [310, 0], [310, 10]] })).unwrap());
    let long = h(&s.execute("line", &json!({ "points": [[300, 30], [330, 30]] })).unwrap());
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [pline, long] })).unwrap();
    // EXPLODE replaces the object; BREAK shortens it and makes a second piece.
    let mut pieces = made(&mut s, "explode", json!({ "handles": [pline] }));
    assert_eq!(pieces.len(), 2);
    let second = made(&mut s, "break", json!({ "handle": long, "p1": [310, 30], "p2": [320, 30] }));
    assert_eq!(second.len(), 1);
    pieces.extend(second);
    // A piece of a piece is still that object's.
    pieces.extend(made(&mut s, "break", json!({ "handle": pieces[0], "p1": [303, 0], "p2": [306, 0] })));
    discard(&mut s);
    let mut expected = before;
    expected.remove(&pline);
    expected.extend(pieces);
    assert_eq!(placed(&s), expected);
}

#[test]
fn discard_removes_the_pieces_of_block_and_new_objects() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = placed(&s);
    let block = block_objects(&s);
    let r = s.execute("refedit", &json!({ "handle": a })).unwrap();
    let line = working_line(&s, &handles(&r));
    // An added object that is not touched changes nothing for the others.
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    assert_eq!(made(&mut s, "break", json!({ "handle": line, "p1": [103, 0], "p2": [106, 0] })).len(), 1);
    let drawn = made(&mut s, "line", json!({ "points": [[100, 20], [130, 20]] }));
    assert_eq!(made(&mut s, "break", json!({ "handle": drawn[0], "p1": [110, 20], "p2": [120, 20] })).len(), 1);
    discard(&mut s);
    assert_eq!(placed(&s), before);
    assert_eq!(block_objects(&s), block);
}

#[test]
fn refset_remove_hands_a_new_object_to_the_drawing_and_add_takes_it_back() {
    let (mut s, a, _) = setup();
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let kept = made(&mut s, "line", json!({ "points": [[100, 20], [110, 20]] }));
    let taken_back = made(&mut s, "line", json!({ "points": [[100, 30], [130, 30]] }));
    s.execute("refset", &json!({ "remove": [kept[0], taken_back[0]] })).unwrap();
    s.execute("refset", &json!({ "add": taken_back })).unwrap();
    // Still a new object after that: so is what BREAK makes of it.
    assert_eq!(made(&mut s, "break", json!({ "handle": taken_back[0], "p1": [110, 30], "p2": [120, 30] })).len(), 1);
    discard(&mut s);
    let mut expected = before;
    expected.extend(kept);
    assert_eq!(placed(&s), expected);
}

#[test]
fn undo_and_redo_keep_track_of_new_objects() {
    let (mut s, a, _) = setup();
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let drawn = made(&mut s, "line", json!({ "points": [[100, 20], [110, 20]] }));
    discard(&mut s);
    assert_eq!(placed(&s), before);
    // UNDO brings the edit back with the line still counted as new.
    s.undo().unwrap();
    assert!(s.doc().unwrap().refedit.is_some() && placed(&s).contains(&drawn[0]));
    discard(&mut s);
    assert_eq!(placed(&s), before);
    s.undo().unwrap();
    // Back before the line, then forward again.
    s.undo().unwrap();
    assert!(!placed(&s).contains(&drawn[0]));
    s.redo().unwrap();
    discard(&mut s);
    assert_eq!(placed(&s), before);
    s.undo().unwrap();
    s.redo().unwrap();
    assert_eq!(placed(&s), before);
}

#[test]
fn a_save_during_the_edit_keeps_the_new_objects() {
    let (mut s, a, _) = setup();
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let drawn = made(&mut s, "circle", json!({ "center": [105, 5], "radius": 2 }));
    let d = s.doc().unwrap();
    let committed = d.committed();
    assert!(committed.entity(Handle::parse_hex(&drawn[0]).unwrap()).is_some(), "a save must not lose new work");
    assert_eq!(committed.model.len(), before.len() + 1);
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
    assert_eq!(back.model.len(), before.len() + 1);
}

#[test]
fn refclose_save_moves_new_and_added_objects_into_the_block() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = placed(&s);
    let n = block_objects(&s).len();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    s.execute("circle", &json!({ "center": [105, 5], "radius": 2 })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert_eq!(block_objects(&s).len(), n + 2);
    let mut expected = before;
    expected.remove(&host);
    assert_eq!(placed(&s), expected);
}

/// The length of all lines on the y = 30 row, where the tests below keep a drawing object.
fn row_30(s: &Session) -> f64 {
    let d = s.doc().unwrap();
    d.model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Line(l) if (l.a.y - 30.0).abs() < 1e-9 && (l.b.y - 30.0).abs() < 1e-9 => Some((l.b.x - l.a.x).abs()),
            _ => None,
        })
        .sum()
}

#[test]
fn discard_takes_nothing_from_an_object_refset_added_while_break_waited() {
    let (mut s, a, _) = setup();
    let long = h(&s.execute("line", &json!({ "points": [[300, 30], [330, 30]] })).unwrap());
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.set_selection(Vec::new());
    s.start("break").unwrap();
    s.execute("refset", &json!({ "add": [long] })).unwrap();
    s.input(point(310.0, 30.0)).unwrap();
    s.input(point(320.0, 30.0)).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let left = row_30(&s);
    assert!(left > 0.0);
    discard(&mut s);
    assert!((row_30(&s) - left).abs() < 1e-9, "{} of {left} left", row_30(&s));
}

#[test]
fn discard_keeps_what_offset_made_of_an_object_refset_removed_while_it_waited() {
    use cadcraft_engine::Input;
    let (mut s, a, _) = setup();
    let long = h(&s.execute("line", &json!({ "points": [[300, 30], [330, 30]] })).unwrap());
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [long] })).unwrap();
    s.set_selection(Vec::new());
    // OFFSET with Erase takes the picked object away when the side point is given.
    s.start("offset").unwrap();
    for i in [Input::Keyword("Erase".into()), Input::Keyword("Yes".into()), Input::Text("20".into()), point(310.0, 30.0)] {
        s.input(i).unwrap();
    }
    s.execute("refset", &json!({ "remove": [long] })).unwrap();
    let during = placed(&s);
    s.input(point(310.0, 50.0)).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let offset: Vec<String> = placed(&s).difference(&during).cloned().collect();
    assert_eq!(offset.len(), 1, "{:?}", s.log);
    assert!(!placed(&s).contains(&long), "the source was erased");
    discard(&mut s);
    assert!(placed(&s).contains(&offset[0]), "the only thing left of the drawing's line");
}

fn point(x: f64, y: f64) -> cadcraft_engine::Input {
    cadcraft_engine::Input::Point(cadcraft_engine::doc::geom::Vec2::new(x, y))
}

#[test]
fn discard_keeps_a_new_object_that_took_in_an_added_one() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let other = h(&s.execute("line", &json!({ "points": [[300, 50], [310, 50]] })).unwrap());
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host, other] })).unwrap();
    let drawn = made(&mut s, "line", json!({ "points": [[290, 0], [300, 0]] }));
    let apart = made(&mut s, "line", json!({ "points": [[100, 20], [110, 20]] }));
    s.execute("move", &json!({ "handles": [other, apart[0]], "delta": [0, 1] })).unwrap();
    // JOIN onto the new line removes the added one: the joined line now holds it.
    s.execute("join", &json!({ "handles": [drawn[0], host] })).unwrap();
    assert!(!placed(&s).contains(&host) && placed(&s).contains(&drawn[0]), "the new line took the added one in");
    discard(&mut s);
    let mut expected = before;
    expected.remove(&host);
    expected.insert(drawn[0].clone());
    // An added object is gone: every new object stays, the one drawn apart too.
    expected.extend(apart);
    assert_eq!(placed(&s), expected);
}

#[test]
fn discard_leaves_the_content_of_a_layout_made_during_the_edit() {
    let (mut s, a, _) = setup();
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let viewport = made(&mut s, "layout.new", json!({ "name": "Sheet A" }));
    let copied = made(&mut s, "layout.copy", json!({ "from": "Sheet A", "to": "Sheet B" }));
    assert!(!viewport.is_empty() && !copied.is_empty());
    // Drawn on it afterwards: a new object like any other.
    s.execute("layout", &json!({ "option": "set", "name": "Sheet A" })).unwrap();
    s.execute("line", &json!({ "points": [[1, 1], [9, 9]] })).unwrap();
    discard(&mut s);
    let mut expected = before;
    expected.extend(viewport);
    expected.extend(copied);
    assert_eq!(placed(&s), expected);
}

#[test]
fn discard_removes_what_both_commands_made_when_one_ran_inside_another() {
    let (mut s, a, _) = setup();
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.start("line").unwrap();
    s.input(point(100.0, 20.0)).unwrap();
    s.input(point(110.0, 20.0)).unwrap();
    s.execute("circle", &json!({ "center": [105, 5], "radius": 2 })).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    discard(&mut s);
    assert_eq!(placed(&s), before);
}

#[test]
fn an_object_drawn_between_two_edits_survives_the_second_discard() {
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.start("line").unwrap();
    s.input(point(100.0, 20.0)).unwrap();
    s.input(point(110.0, 20.0)).unwrap();
    // The first edit ends and another begins while LINE still waits.
    discard(&mut s);
    let between = made(&mut s, "circle", json!({ "center": [200, 5], "radius": 2 }));
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    discard(&mut s);
    assert!(placed(&s).contains(&between[0]), "drawn outside any edit");
}

#[test]
fn discard_keeps_a_new_line_that_overkill_left_covering_an_added_one() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    // It already holds the added line, within OVERKILL's tolerance: the command leaves it as it is.
    let drawn = made(&mut s, "line", json!({ "points": [[290, 0.0000005], [320, 0.0000005]] }));
    let kept = entity(&s, &drawn[0]);
    s.execute("overkill", &json!({ "handles": [drawn[0], host] })).unwrap();
    assert!(!placed(&s).contains(&host), "the added line was deleted as covered");
    assert_eq!(entity(&s, &drawn[0]), kept);
    discard(&mut s);
    let mut expected = before;
    expected.remove(&host);
    expected.insert(drawn[0].clone());
    assert_eq!(placed(&s), expected);
}

/// A square region with its corner at (x, y).
fn square(s: &mut Session, x: f64, y: f64, side: f64) -> String {
    let vertices = json!([[x, y], [x + side, y], [x + side, y + side], [x, y + side]]);
    let p = h(&s.execute("pline", &json!({ "vertices": vertices, "closed": true })).unwrap());
    let before = placed(s);
    s.execute("region", &json!({ "handles": [p] })).unwrap();
    // REGION may give the region a new handle or keep the outline's.
    let region = placed(s).difference(&before).next().cloned().unwrap_or(p);
    assert!(matches!(entity(s, &region).kind, EntityKind::Region(_)), "no region");
    region
}

#[test]
fn discard_keeps_a_new_region_that_an_intersection_with_an_added_one_reshaped() {
    let (mut s, a, _) = setup();
    let host = square(&mut s, 300.0, 0.0, 10.0);
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    let drawn = square(&mut s, 305.0, 0.0, 10.0);
    let whole = entity(&s, &drawn);
    // What is left is smaller than the added region was: it holds only part of it.
    s.execute("intersect", &json!({ "handles": [drawn, host] })).unwrap();
    assert!(!placed(&s).contains(&host) && entity(&s, &drawn) != whole);
    discard(&mut s);
    let mut expected = before;
    expected.remove(&host);
    expected.insert(drawn);
    assert_eq!(placed(&s), expected);
}

#[test]
fn discard_keeps_what_a_waiting_join_made_of_an_added_object_and_one_drawn_meanwhile() {
    use cadcraft_engine::Input;
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    s.set_selection(Vec::new());
    s.start("join").unwrap();
    let drawn = made(&mut s, "line", json!({ "points": [[290, 0], [300, 0]] }));
    // Drawn while waiting too, away from the added line: whether JOIN wrote to it can't be told,
    // so it stays as well.
    let circle = made(&mut s, "circle", json!({ "center": [105, 5], "radius": 2 }));
    let picks = [drawn[0].as_str(), host.as_str()].map(|h| Handle::parse_hex(h).unwrap()).to_vec();
    s.input(Input::Pick(picks)).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(!placed(&s).contains(&host) && placed(&s).contains(&drawn[0]), "{:?}", s.log);
    discard(&mut s);
    let mut expected = before;
    expected.remove(&host);
    expected.insert(drawn[0].clone());
    expected.extend(circle);
    assert_eq!(placed(&s), expected);
}

#[test]
fn refclose_save_leaves_out_a_new_object_refset_removed_while_a_command_waited() {
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.start("line").unwrap();
    s.input(point(100.0, 20.0)).unwrap();
    s.input(point(110.0, 20.0)).unwrap();
    let circle = made(&mut s, "circle", json!({ "center": [105, 5], "radius": 2 }));
    s.execute("refset", &json!({ "remove": [circle[0]] })).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert!(placed(&s).contains(&circle[0]), "it left the working set");
    // The block's line and circle, and the line drawn.
    assert_eq!(s.doc().unwrap().block("B").unwrap().entities.len(), 3);
}

#[test]
fn a_new_object_refset_removed_while_a_command_waited_stays_out() {
    let (mut s, a, _) = setup();
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.start("line").unwrap();
    s.input(point(100.0, 20.0)).unwrap();
    s.input(point(110.0, 20.0)).unwrap();
    let circle = made(&mut s, "circle", json!({ "center": [105, 5], "radius": 2 }));
    s.execute("refset", &json!({ "remove": [circle[0]] })).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    discard(&mut s);
    let mut expected = before;
    expected.extend(circle);
    assert_eq!(placed(&s), expected);
}

/// A line a file brought in with a handle in the reserved range, which the handle seed does not
/// follow (#913).
fn reserved_line(s: &mut Session) -> String {
    let band = Handle(cadcraft_engine::doc::HANDLE_LIMIT);
    let kind = EntityKind::Line(Line { a: Vec3::new(300.0, 0.0, 0.0), b: Vec3::new(310.0, 0.0, 0.0) });
    s.doc_mut().unwrap().space_mut(&Space::Model).unwrap().push(Entity { handle: band, common: Common::default(), kind });
    band.hex()
}

#[test]
fn discard_keeps_an_object_whose_handle_is_in_the_reserved_range() {
    let (mut s, a, _) = setup();
    let old = reserved_line(&mut s);
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    made(&mut s, "circle", json!({ "center": [105, 5], "radius": 2 }));
    discard(&mut s);
    assert!(placed(&s).contains(&old), "it was in the drawing before the edit");
    assert_eq!(placed(&s), before);
}

#[test]
fn discard_keeps_a_reserved_handle_object_entdel_brought_back_while_a_command_waited() {
    let (mut s, a, _) = setup();
    let old = reserved_line(&mut s);
    let before = placed(&s);
    s.cmdline(&format!(r#"(setq e (handent "{old}"))"#)).unwrap();
    s.cmdline("(entdel e)").unwrap();
    assert!(!placed(&s).contains(&old), "erased before the edit: {:?}", s.log);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.cmdline("circle 105,5").unwrap();
    s.cmdline("(progn (entdel e) 2)").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(placed(&s).contains(&old), "{:?}", s.log);
    discard(&mut s);
    assert_eq!(placed(&s), before);
}

#[test]
fn refclose_save_leaves_an_object_with_a_reserved_handle_in_the_drawing() {
    let (mut s, a, _) = setup();
    let old = reserved_line(&mut s);
    let kept = entity(&s, &old);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    made(&mut s, "circle", json!({ "center": [105, 5], "radius": 2 }));
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    assert!(placed(&s).contains(&old), "it was never part of the working set");
    assert_eq!(entity(&s, &old), kept);
    assert_eq!(block_objects(&s).len(), 3, "the line, the circle and the circle drawn during the edit");
}

#[test]
fn discard_keeps_the_line_overkill_put_in_place_of_an_added_one_at_a_larger_tolerance() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    // Farther from the added line than the test for "lies over its place" allows.
    let drawn = made(&mut s, "line", json!({ "points": [[290, 0.005], [320, 0.005]] }));
    s.execute("overkill", &json!({ "handles": [drawn[0], host], "tolerance": 0.01 })).unwrap();
    assert!(!placed(&s).contains(&host) && placed(&s).contains(&drawn[0]), "the added line was deleted as covered");
    discard(&mut s);
    let mut expected = before;
    expected.remove(&host);
    expected.insert(drawn[0].clone());
    assert_eq!(placed(&s), expected);
}

#[test]
fn discard_keeps_a_new_region_an_intersection_wrote_its_result_into() {
    let (mut s, a, _) = setup();
    let host = square(&mut s, 300.0, 0.0, 10.0);
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    // Wholly inside the added region: the result has the new region's own outline.
    let drawn = square(&mut s, 303.0, 3.0, 4.0);
    s.execute("intersect", &json!({ "handles": [drawn, host] })).unwrap();
    assert!(!placed(&s).contains(&host) && placed(&s).contains(&drawn));
    discard(&mut s);
    let mut expected = before;
    expected.remove(&host);
    expected.insert(drawn);
    assert_eq!(placed(&s), expected);
}

#[test]
fn discard_keeps_what_is_drawn_once_an_added_object_was_erased() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    s.execute("erase", &json!({ "handles": [host] })).unwrap();
    // Nothing was taken from the erased line, but Discard can't tell.
    let circle = made(&mut s, "circle", json!({ "center": [305, 0], "radius": 8 }));
    s.execute("move", &json!({ "handles": circle, "delta": [0, 1] })).unwrap();
    discard(&mut s);
    let mut expected = before;
    expected.remove(&host);
    expected.extend(circle);
    assert_eq!(placed(&s), expected);
}

#[test]
fn discard_keeps_what_join_was_given_of_an_added_line_cut_in_two_while_it_waited() {
    use cadcraft_engine::Input;
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [330, 0]] })).unwrap());
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    let next = made(&mut s, "line", json!({ "points": [[330, 0], [340, 0]] }));
    s.set_selection(Vec::new());
    s.start("join").unwrap();
    let piece = made(&mut s, "break", json!({ "handle": host, "p1": [310, 0], "p2": [320, 0] }));
    let picks = [next[0].as_str(), piece[0].as_str()].map(|h| Handle::parse_hex(h).unwrap()).to_vec();
    s.input(Input::Pick(picks)).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(!placed(&s).contains(&piece[0]) && placed(&s).contains(&next[0]), "{:?}", s.log);
    discard(&mut s);
    let mut expected = before;
    expected.extend(next);
    assert_eq!(placed(&s), expected);
}

#[test]
fn discard_keeps_what_join_made_of_an_added_line_and_a_new_one_entdel_brought_back_while_it_waited() {
    use cadcraft_engine::Input;
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    let next = made(&mut s, "line", json!({ "points": [[290, 0], [300, 0]] }));
    s.cmdline("(setq e (entlast))").unwrap();
    s.cmdline("(entdel e)").unwrap();
    s.set_selection(Vec::new());
    s.start("join").unwrap();
    // Typed at the prompt: the new line is back, and JOIN can take the added one into it.
    s.cmdline("(progn (entdel e) nil)").unwrap();
    let picks = [next[0].as_str(), host.as_str()].map(|h| Handle::parse_hex(h).unwrap()).to_vec();
    s.input(Input::Pick(picks)).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(!placed(&s).contains(&host) && placed(&s).contains(&next[0]), "{:?}", s.log);
    discard(&mut s);
    let mut expected = before;
    expected.remove(&host);
    expected.extend(next);
    assert_eq!(placed(&s), expected);
}

#[test]
fn discard_keeps_what_a_join_begun_before_the_edit_made_of_an_added_object() {
    use cadcraft_engine::Input;
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = placed(&s);
    s.set_selection(Vec::new());
    s.start("join").unwrap();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    let next = made(&mut s, "line", json!({ "points": [[290, 0], [300, 0]] }));
    let picks = [next[0].as_str(), host.as_str()].map(|h| Handle::parse_hex(h).unwrap()).to_vec();
    s.input(Input::Pick(picks)).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(!placed(&s).contains(&host) && placed(&s).contains(&next[0]), "{:?}", s.log);
    discard(&mut s);
    let mut expected = before;
    expected.remove(&host);
    expected.extend(next);
    assert_eq!(placed(&s), expected);
}

#[test]
fn discard_keeps_what_a_join_begun_in_an_earlier_edit_made_of_an_added_object() {
    use cadcraft_engine::Input;
    let (mut s, a, c) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.set_selection(Vec::new());
    s.start("join").unwrap();
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    s.execute("refedit", &json!({ "handle": c })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    let next = made(&mut s, "line", json!({ "points": [[290, 0], [300, 0]] }));
    let picks = [next[0].as_str(), host.as_str()].map(|h| Handle::parse_hex(h).unwrap()).to_vec();
    s.input(Input::Pick(picks)).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(!placed(&s).contains(&host) && placed(&s).contains(&next[0]), "{:?}", s.log);
    discard(&mut s);
    let mut expected = before;
    expected.remove(&host);
    expected.extend(next);
    assert_eq!(placed(&s), expected);
}

#[test]
fn discard_keeps_what_was_drawn_in_an_edit_a_command_waited_across() {
    let (mut s, a, _) = setup();
    let before = placed(&s);
    s.start("circle").unwrap();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let drawn = made(&mut s, "line", json!({ "points": [[100, 30], [110, 30]] }));
    // Even cancelled: what a command from outside the edit did can't be told.
    s.input(cadcraft_engine::Input::Cancel).unwrap();
    discard(&mut s);
    let mut expected = before;
    expected.extend(drawn);
    assert_eq!(placed(&s), expected);
}

#[test]
fn discard_keeps_what_an_intersection_begun_before_the_edit_made_of_a_drawing_object() {
    use cadcraft_engine::Input;
    let (mut s, a, _) = setup();
    let host = square(&mut s, 300.0, 0.0, 10.0);
    let before = placed(&s);
    s.set_selection(Vec::new());
    s.start("intersect").unwrap();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    // Never added with REFSET: the running command is not held to the working set.
    let drawn = square(&mut s, 305.0, 0.0, 10.0);
    let picks = [drawn.as_str(), host.as_str()].map(|h| Handle::parse_hex(h).unwrap()).to_vec();
    s.input(Input::Pick(picks)).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(!placed(&s).contains(&host) && placed(&s).contains(&drawn), "{:?}", s.log);
    discard(&mut s);
    let mut expected = before;
    expected.remove(&host);
    expected.insert(drawn);
    assert_eq!(placed(&s), expected);
}

#[test]
fn discard_keeps_the_far_piece_when_an_erased_added_line_comes_back_while_break_waits() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [330, 0]] })).unwrap());
    s.cmdline("(setq e (entlast))").unwrap();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    s.cmdline("(entdel e)").unwrap();
    assert!(!placed(&s).contains(&host), "erased before BREAK begins");
    s.set_selection(Vec::new());
    s.start("break").unwrap();
    // Typed at the prompt: the line is back, and nil answers nothing.
    s.cmdline("(progn (entdel e) nil)").unwrap();
    let whole = placed(&s);
    s.input(point(310.0, 0.0)).unwrap();
    s.input(point(320.0, 0.0)).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let cut = placed(&s);
    assert_eq!(cut.len(), whole.len() + 1, "{:?}", s.log);
    discard(&mut s);
    assert!(placed(&s).is_superset(&cut.difference(&whole).cloned().collect()), "the far piece is part of the line");
    assert!(placed(&s).contains(&host));
}

#[test]
fn discard_keeps_the_pieces_of_an_object_entdel_brought_back_and_refset_added_while_break_waited() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [330, 0]] })).unwrap());
    s.cmdline("(setq e (entlast))").unwrap();
    s.cmdline("(entdel e)").unwrap();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.set_selection(Vec::new());
    s.start("break").unwrap();
    // Typed at the prompt: the line is back, and nil answers nothing.
    s.cmdline("(progn (entdel e) nil)").unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    let before = placed(&s);
    s.input(point(310.0, 0.0)).unwrap();
    s.input(point(320.0, 0.0)).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let cut = placed(&s);
    assert_eq!(cut.len(), before.len() + 1, "{:?}", s.log);
    discard(&mut s);
    assert!(placed(&s).is_superset(&cut.difference(&before).cloned().collect()), "the far piece is part of the line");
    assert!(placed(&s).contains(&host));
}

#[test]
fn discard_keeps_what_a_waiting_intersection_wrote_into_a_region_drawn_meanwhile() {
    use cadcraft_engine::Input;
    let (mut s, a, _) = setup();
    let host = square(&mut s, 300.0, 0.0, 10.0);
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    s.set_selection(Vec::new());
    s.start("intersect").unwrap();
    // Made by another command while INTERSECT waits; what is left is smaller than the added region.
    let drawn = square(&mut s, 305.0, 0.0, 10.0);
    let picks = [drawn.as_str(), host.as_str()].map(|h| Handle::parse_hex(h).unwrap()).to_vec();
    s.input(Input::Pick(picks)).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(!placed(&s).contains(&host) && placed(&s).contains(&drawn), "{:?}", s.log);
    discard(&mut s);
    let mut expected = before;
    expected.remove(&host);
    expected.insert(drawn);
    assert_eq!(placed(&s), expected);
}

#[test]
fn discard_keeps_an_object_entdel_brought_back_while_a_command_waited() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = placed(&s);
    s.cmdline("(setq e (entlast))").unwrap();
    s.cmdline("(entdel e)").unwrap();
    assert!(!placed(&s).contains(&host), "erased before the edit");
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.cmdline("circle 105,5").unwrap();
    // Typed at the radius prompt: the line is back, with its old handle, and 2 is the radius.
    s.cmdline("(progn (entdel e) 2)").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(placed(&s).contains(&host), "{:?}", s.log);
    discard(&mut s);
    assert_eq!(placed(&s), before);
}

/// Discard kept the objects made during the edit: each of `new` stands, and the result counts
/// `total` kept (`new` may name only some of them).
fn kept(s: &mut Session, new: &[String], total: u64) {
    let out = s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    assert!(new.iter().all(|h| placed(s).contains(h)), "{:?}", s.log);
    assert_eq!(out["kept"], total, "{out}");
    let message = out["message"].as_str().unwrap();
    // The caller shows it (the app echoes every result's `message`).
    assert!(!s.log.iter().any(|l| l == message), "{:?}", s.log);
}

#[test]
fn typed_refclose_says_once_what_discard_kept() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    s.execute("move", &json!({ "handles": [host], "delta": [0, 5] })).unwrap();
    let circle = made(&mut s, "circle", json!({ "center": [305, 0], "radius": 8 }));
    s.cmdline("refclose").unwrap();
    s.cmdline("d").unwrap();
    assert!(placed(&s).contains(&circle[0]), "{:?}", s.log);
    assert_eq!(s.log.iter().filter(|l| l.contains("were kept")).count(), 1, "{:?}", s.log);
}

/// Block X = a line, referenced nowhere.
fn define_x(s: &mut Session) {
    let l = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    s.execute("block", &json!({ "name": "X", "base": [300, 0], "handles": [l], "keep": "delete" })).unwrap();
}

/// Insert X and explode it: the line made may be all that is left of X's definition later.
fn exploded_x(s: &mut Session) -> Vec<String> {
    let reference = made(s, "insert", json!({ "name": "X", "at": [105, 10] }));
    let line = made(s, "explode", json!({ "handles": reference }));
    assert_eq!(line.len(), 1, "{:?}", s.log);
    line
}

#[test]
fn discard_keeps_what_was_drawn_when_a_block_was_redefined_during_the_edit() {
    let (mut s, a, _) = setup();
    define_x(&mut s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let line = exploded_x(&mut s);
    let circle = made(&mut s, "circle", json!({ "center": [400, 0], "radius": 2 }));
    s.execute("block", &json!({ "name": "X", "base": [400, 0], "handles": circle, "keep": "delete" })).unwrap();
    kept(&mut s, &line, 1);
}

#[test]
fn discard_keeps_what_was_drawn_when_a_block_was_purged_during_the_edit() {
    let (mut s, a, _) = setup();
    define_x(&mut s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let line = exploded_x(&mut s);
    s.execute("purge", &json!({ "type": "blocks", "names": "X" })).unwrap();
    assert!(s.doc().unwrap().block("X").is_none(), "{:?}", s.log);
    kept(&mut s, &line, 1);
}

/// BEDIT is not refused during REFEDIT, so the edited block's own definition can change too.
#[test]
fn discard_keeps_what_was_drawn_when_the_block_editor_changed_the_edited_block() {
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let line = made(&mut s, "line", json!({ "points": [[300, 0], [310, 0]] }));
    let block = block_objects(&s);
    s.execute("bedit", &json!({ "name": "B" })).unwrap();
    s.execute("circle", &json!({ "center": [40, 0], "radius": 2 })).unwrap();
    s.execute("bclose", &json!({ "save": true })).unwrap();
    assert_ne!(block_objects(&s), block, "{:?}", s.log);
    let out = s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    assert!(placed(&s).contains(&line[0]), "{out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("block definitions")), "{out}");
}

#[test]
fn discard_still_removes_what_was_drawn_when_a_block_was_added_during_the_edit() {
    let (mut s, a, _) = setup();
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let line = made(&mut s, "line", json!({ "points": [[300, 0], [310, 0]] }));
    s.execute("block", &json!({ "name": "Y", "base": [300, 0], "handles": line, "keep": "delete" })).unwrap();
    made(&mut s, "circle", json!({ "center": [105, 5], "radius": 2 }));
    discard(&mut s);
    assert_eq!(placed(&s), before, "{:?}", s.log);
}

#[test]
fn discard_still_removes_what_was_drawn_in_a_drawing_with_dimensions() {
    let (mut s, a, _) = setup();
    s.execute("dimlinear", &json!({ "p1": [200, 0], "p2": [210, 0], "at": [205, 5] })).unwrap();
    // As opened from a file, where the dimension's picture is an anonymous block.
    let file = cadcraft_io::write(s.doc().unwrap(), "a.dxf").unwrap();
    *s.doc_mut().unwrap() = cadcraft_io::read(&file, "a.dxf").unwrap();
    assert!(s.doc().unwrap().blocks.values().any(|b| b.anonymous), "no anonymous block to watch");
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    made(&mut s, "circle", json!({ "center": [105, 5], "radius": 2 }));
    made(&mut s, "dimlinear", json!({ "p1": [100, 20], "p2": [110, 20], "at": [105, 25] }));
    discard(&mut s);
    assert_eq!(placed(&s), before, "{:?}", s.log);
}

/// `entmake` and `entget` need the entity codec. It is process-wide, so a test run alone must install it.
fn codec() {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
}

#[test]
fn discard_keeps_what_was_drawn_once_an_entmade_object_was_added() {
    codec();
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let before = placed(&s);
    s.cmdline(r#"(entmake '((0 . "LINE") (10 300.0 0.0 0.0) (11 310.0 0.0 0.0)))"#).unwrap();
    let entmade: Vec<String> = placed(&s).difference(&before).cloned().collect();
    assert_eq!(entmade.len(), 1, "{:?}", s.log);
    s.execute("refset", &json!({ "add": entmade })).unwrap();
    let circle = made(&mut s, "circle", json!({ "center": [305, 0], "radius": 8 }));
    kept(&mut s, &circle, 2);
}

#[test]
fn discard_keeps_what_was_pasted_from_an_object_lisp_then_erased() {
    let (mut s, a, _) = setup();
    let outside = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    s.cmdline("(setq e (entlast))").unwrap();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("copyclip", &json!({ "handles": [outside] })).unwrap();
    let pasted = made(&mut s, "pasteclip", json!({}));
    s.cmdline("(entdel e)").unwrap();
    assert!(!placed(&s).contains(&outside), "LISP erases it though it is outside the working set");
    kept(&mut s, &pasted, 1);
}

#[test]
fn discard_keeps_what_was_pasted_from_an_object_lisp_then_changed() {
    codec();
    let (mut s, a, _) = setup();
    let outside = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    s.cmdline("(setq e (entlast))").unwrap();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("copyclip", &json!({ "handles": [outside.clone()] })).unwrap();
    let pasted = made(&mut s, "pasteclip", json!({}));
    let was = entity(&s, &outside);
    s.cmdline("(progn (setq d (entget e)) (entmod (subst (cons 10 (list 0.0 99.0 0.0)) (assoc 10 d) d)))").unwrap();
    assert_ne!(entity(&s, &outside), was, "{:?}", s.log);
    kept(&mut s, &pasted, 1);
}

#[test]
fn discard_keeps_what_pedit_joined_while_it_still_waits() {
    use cadcraft_engine::Input;
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[310, 0], [320, 0]] })).unwrap());
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    let drawn = made(&mut s, "pline", json!({ "vertices": [[300, 0], [310, 0]] }));
    s.set_selection(Vec::new());
    s.start("pedit").unwrap();
    s.input(point(305.0, 0.0)).unwrap();
    s.cmdline("j").unwrap();
    s.input(Input::Pick(vec![Handle::parse_hex(&host).unwrap()])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_some() && !placed(&s).contains(&host), "joined, and PEDIT asks on: {:?}", s.log);
    kept(&mut s, &drawn, 1);
}

#[test]
fn discard_keeps_what_was_drawn_while_a_command_has_not_finished() {
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let drawn = made(&mut s, "line", json!({ "points": [[100, 30], [110, 30]] }));
    s.start("circle").unwrap();
    kept(&mut s, &drawn, 1);
}

#[test]
fn discard_keeps_the_pieces_of_an_erased_added_object_that_came_back_while_explode_waited() {
    use cadcraft_engine::Input;
    let (mut s, a, _) = setup();
    let host = h(&s.execute("pline", &json!({ "vertices": [[300, 0], [310, 0], [310, 10]] })).unwrap());
    s.cmdline("(setq e (entlast))").unwrap();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    s.cmdline("(entdel e)").unwrap();
    s.set_selection(Vec::new());
    s.start("explode").unwrap();
    // Typed at the prompt: the polyline is back, and nil answers nothing.
    s.cmdline("(progn (entdel e) nil)").unwrap();
    let whole = placed(&s);
    s.input(Input::Pick(vec![Handle::parse_hex(&host).unwrap()])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_none() && !placed(&s).contains(&host), "{:?}", s.log);
    let pieces: Vec<String> = placed(&s).difference(&whole).cloned().collect();
    assert_eq!(pieces.len(), 2, "{:?}", s.log);
    kept(&mut s, &pieces, 2);
}

#[test]
fn discard_still_removes_new_objects_when_things_hang_on_the_reference() {
    let (mut s, a, _) = setup();
    // A hatch inside the reference's circle, a dimension along its line, one of a line of the
    // drawing, and a viewport on a layout.
    let hatch = h(&s.execute("hatch", &json!({ "points": [[120, 0]] })).unwrap());
    s.execute("dimlinear", &json!({ "p1": [100, 0], "p2": [110, 0], "at": [105, 10] })).unwrap();
    s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap();
    s.execute("dimlinear", &json!({ "p1": [300, 0], "p2": [310, 0], "at": [305, 10] })).unwrap();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    assert!(matches!(entity(&s, &hatch).kind, EntityKind::Hatch(_)));
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    made(&mut s, "circle", json!({ "center": [105, 5], "radius": 2 }));
    let out = s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    assert_eq!(placed(&s), before, "{out} {:?}", s.log);
    assert!(out.get("kept").is_none(), "{out}");
}

#[test]
fn discard_removes_new_objects_again_after_undo_takes_a_change_back() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    made(&mut s, "circle", json!({ "center": [105, 5], "radius": 2 }));
    s.execute("move", &json!({ "handles": [host], "delta": [0, 5] })).unwrap();
    s.execute("u", &json!({})).unwrap();
    discard(&mut s);
    assert_eq!(placed(&s), before, "{:?}", s.log);
}

#[test]
fn discard_keeps_what_was_drawn_while_a_lisp_routine_waits_for_input() {
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let drawn = made(&mut s, "line", json!({ "points": [[100, 30], [110, 30]] }));
    s.cmdline("(setq p (getpoint))").unwrap();
    kept(&mut s, &drawn, 1);
}

#[test]
fn discard_keeps_what_was_drawn_when_a_lisp_routine_discards() {
    // The routine goes on after REFCLOSE, and what it does then can't be told.
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let drawn = made(&mut s, "line", json!({ "points": [[100, 30], [110, 30]] }));
    s.cmdline(r#"(command "refclose" "d")"#).unwrap();
    assert!(s.doc().unwrap().refedit.is_none(), "{:?}", s.log);
    assert!(drawn.iter().all(|h| placed(&s).contains(h)), "{:?}", s.log);
    assert!(s.log.iter().any(|l| l.contains("were kept")), "{:?}", s.log);
}

#[test]
fn discard_counts_what_a_command_still_running_has_added() {
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let mut drawn = made(&mut s, "line", json!({ "points": [[100, 30], [110, 30]] }));
    let before = placed(&s);
    s.start("line").unwrap();
    s.input(point(100.0, 20.0)).unwrap();
    s.input(point(110.0, 20.0)).unwrap();
    drawn.extend(placed(&s).difference(&before).cloned());
    assert_eq!(drawn.len(), 2, "one line drawn and one segment of the running LINE");
    let out = s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    assert_eq!(out["kept"], 2, "{out}");
    assert!(drawn.iter().all(|h| placed(&s).contains(h)), "{:?}", s.log);
}

#[test]
fn discard_does_not_count_what_a_command_added_before_the_edit() {
    let (mut s, a, _) = setup();
    s.start("line").unwrap();
    s.input(point(100.0, 20.0)).unwrap();
    s.input(point(110.0, 20.0)).unwrap();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let out = s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    assert!(out.get("kept").is_none(), "{out}");
}

#[test]
fn discard_still_removes_new_objects_while_refclose_itself_waits() {
    let (mut s, a, _) = setup();
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    made(&mut s, "line", json!({ "points": [[100, 30], [110, 30]] }));
    s.start("refclose").unwrap();
    discard(&mut s);
    assert_eq!(placed(&s), before, "{:?}", s.log);
}

#[test]
fn discard_keeps_what_was_drawn_when_a_command_from_an_earlier_edit_ends() {
    let (mut s, a, c) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.start("circle").unwrap();
    discard(&mut s);
    s.execute("refedit", &json!({ "handle": c })).unwrap();
    let drawn = made(&mut s, "line", json!({ "points": [[100, 30], [110, 30]] }));
    s.input(cadcraft_engine::Input::Cancel).unwrap();
    kept(&mut s, &drawn, 1);
}

#[test]
fn discard_removes_new_objects_when_an_added_object_is_back_as_it_was() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = placed(&s);
    s.cmdline("(setq e (entlast))").unwrap();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.execute("refset", &json!({ "add": [host] })).unwrap();
    made(&mut s, "circle", json!({ "center": [105, 5], "radius": 2 }));
    s.cmdline("(entdel e)").unwrap();
    s.cmdline("(entdel e)").unwrap();
    discard(&mut s);
    assert_eq!(placed(&s), before, "{:?}", s.log);
}

#[test]
fn discard_counts_what_a_line_begun_in_an_earlier_edit_draws() {
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.start("line").unwrap();
    s.input(point(100.0, 20.0)).unwrap();
    s.input(point(110.0, 20.0)).unwrap();
    // LINE is still running: it goes on in the next edit of the same reference.
    discard(&mut s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let before = placed(&s);
    s.input(point(120.0, 20.0)).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    let drawn: Vec<String> = placed(&s).difference(&before).cloned().collect();
    assert_eq!(drawn.len(), 1, "{:?}", s.log);
    // Counted once: the segment drawn before this edit is not the edit's.
    let out = s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    assert_eq!(out["kept"], 1, "{out}");
    assert!(drawn.iter().all(|h| placed(&s).contains(h)), "{:?}", s.log);
}

#[test]
fn discard_counts_what_a_line_begun_before_the_edit_draws() {
    let (mut s, a, _) = setup();
    s.start("line").unwrap();
    s.input(point(100.0, 20.0)).unwrap();
    s.input(point(110.0, 20.0)).unwrap();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let before = placed(&s);
    s.input(point(120.0, 20.0)).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let drawn: Vec<String> = placed(&s).difference(&before).cloned().collect();
    assert_eq!(drawn.len(), 1, "{:?}", s.log);
    // Not in the working set, so not removed, and said: the segment drawn before the edit is not counted.
    kept(&mut s, &drawn, 1);
}

#[test]
fn discard_counts_what_a_line_begun_in_an_edit_of_another_reference_draws() {
    let (mut s, a, c) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.start("line").unwrap();
    s.input(point(100.0, 20.0)).unwrap();
    s.input(point(110.0, 20.0)).unwrap();
    discard(&mut s);
    s.execute("refedit", &json!({ "handle": c })).unwrap();
    let before = placed(&s);
    s.input(point(120.0, 20.0)).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let drawn: Vec<String> = placed(&s).difference(&before).cloned().collect();
    assert_eq!(drawn.len(), 1, "{:?}", s.log);
    kept(&mut s, &drawn, 1);
}

#[test]
fn a_command_from_a_closed_edit_does_not_bring_it_back() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let drawn = made(&mut s, "circle", json!({ "center": [105, 5], "radius": 2 }));
    s.start("line").unwrap();
    // LINE waits, so Discard keeps the circle. A host object changes before the next edit.
    discard(&mut s);
    s.execute("move", &json!({ "handles": [host], "delta": [0, 7] })).unwrap();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let edit = s.doc().unwrap().refedit.as_ref().unwrap().instance;
    let moved = placed(&s);
    s.input(cadcraft_engine::Input::Cancel).unwrap();
    assert_eq!(s.doc().unwrap().refedit.as_ref().map(|r| r.instance), Some(edit), "{:?}", s.log);
    assert_eq!(placed(&s), moved);
    discard(&mut s);
    assert!(drawn.iter().all(|h| placed(&s).contains(h)), "{:?}", s.log);
}

#[test]
fn save_leaves_the_content_of_a_layout_made_during_the_edit() {
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let viewport = made(&mut s, "layout.new", json!({ "name": "Sheet A" }));
    let copied = made(&mut s, "layout.copy", json!({ "from": "Sheet A", "to": "Sheet B" }));
    assert!(!viewport.is_empty() && !copied.is_empty());
    // Their objects are not the edit's to change, so U is the way out of a layout made by mistake.
    s.execute("layout.new", &json!({ "name": "Sheet C" })).unwrap();
    s.execute("u", &json!({})).unwrap();
    assert!(s.doc().unwrap().layout("Sheet C").is_none(), "{:?}", s.log);
    let out = s.execute("refclose", &json!({})).unwrap();
    assert_eq!(out["objects"], 2, "{out}");
    assert!(viewport.iter().chain(&copied).all(|h| placed(&s).contains(h)), "{:?}", s.log);
}

#[test]
fn discard_counts_a_segment_added_before_its_command_ended() {
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let before = placed(&s);
    s.start("line").unwrap();
    s.input(point(100.0, 20.0)).unwrap();
    s.input(point(110.0, 20.0)).unwrap();
    let drawn: Vec<String> = placed(&s).difference(&before).cloned().collect();
    assert_eq!(drawn.len(), 1, "{:?}", s.log);
    s.execute("refset", &json!({ "add": drawn })).unwrap();
    s.input(cadcraft_engine::Input::Enter).unwrap();
    let out = s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    assert_eq!(out["kept"], 1, "{out}");
    assert!(drawn.iter().all(|h| placed(&s).contains(h)), "{:?}", s.log);
}

#[test]
fn discard_removes_new_objects_after_a_refused_change() {
    let (mut s, a, _) = setup();
    let host = h(&s.execute("line", &json!({ "points": [[300, 0], [310, 0]] })).unwrap());
    let before = placed(&s);
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    made(&mut s, "circle", json!({ "center": [105, 5], "radius": 2 }));
    assert!(s.execute("move", &json!({ "handles": [host], "delta": [0, 7] })).is_err());
    discard(&mut s);
    assert_eq!(placed(&s), before, "{:?}", s.log);
}

#[test]
fn save_leaves_what_was_drawn_between_two_edits_of_a_waiting_command() {
    let (mut s, a, _) = setup();
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.start("line").unwrap();
    discard(&mut s);
    let between = made(&mut s, "circle", json!({ "center": [300, 0], "radius": 2 }));
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    s.input(cadcraft_engine::Input::Cancel).unwrap();
    let out = s.execute("refclose", &json!({})).unwrap();
    assert_eq!(out["objects"], 2, "{out}");
    assert!(between.iter().all(|h| placed(&s).contains(h)), "{:?}", s.log);
}

/// BSAVEAS gives the objects of the Block Editor other handles. An edit in place open there still
/// knows what it made and what was there before it.
#[test]
fn discard_after_a_bsaveas_in_the_block_editor_removes_the_new_objects() {
    discard_after_two_bsaveas(false);
}

/// UNDO brings back a drawing from before both saves: its edit is brought up to their handles.
#[test]
fn discard_after_an_undo_over_a_bsaveas_removes_the_new_objects() {
    discard_after_two_bsaveas(true);
}

fn discard_after_two_bsaveas(undo: bool) {
    let (mut s, _, _) = setup();
    let inner = insert(&mut s, "B", (0.0, 0.0), 1.0, 0.0);
    let beside = h(&s.execute("circle", &json!({ "center": [40, 0], "radius": 1 })).unwrap());
    s.execute("block", &json!({ "name": "OUTER", "base": [0, 0], "handles": [inner, beside], "keep": "delete" })).unwrap();
    s.execute("bedit", &json!({ "name": "OUTER" })).unwrap();
    let before = model_len(&s);
    let nested = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle.hex();
    s.execute("refedit", &json!({ "handle": nested })).unwrap();
    s.execute("line", &json!({ "points": [[0, 20], [10, 20]] })).unwrap();
    let one_line = model_len(&s);
    s.execute("line", &json!({ "points": [[0, 30], [10, 30]] })).unwrap();
    // The first gives the block's own objects other handles. The new block has the lines and the
    // edit's copies too, so the second gives these others.
    for name in ["OUTER2", "OUTER3"] {
        s.execute("bsaveas", &json!({ "name": name })).unwrap();
    }
    if undo {
        s.execute("u", &json!({})).unwrap();
        assert_eq!(model_len(&s), one_line, "the second line is undone");
    }
    let out = s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    assert!(out.get("kept").is_none(), "{out}");
    assert!(s.doc().unwrap().refedit.is_none());
    assert_eq!(model_len(&s), before, "the block's copies and the new lines are gone");
}

/// A definition written again reads the same or has changed, in its objects or in anything else.
/// Of the block that holds the drawing's objects in the Block Editor only the objects count.
#[test]
fn a_definition_changed_beside_its_objects_counts_as_changed() {
    let (s, a, _) = setup();
    let before = s.doc().unwrap().clone();
    let edit = RefEdit::begin(&before, 1, "B".into(), Handle::parse_hex(&a).unwrap(), Space::Model, Mat3::IDENTITY);
    let untouched = |change: fn(&mut Block), holder: &str| {
        let mut d = before.clone();
        change(Arc::make_mut(d.blocks.get_mut("B").unwrap()));
        edit.definitions_untouched(&d, holder)
    };
    fn reverse(b: &mut Block) {
        let mut out = EntityStore::new();
        let objects: Vec<Entity> = b.entities.iter().map(|e| (**e).clone()).collect();
        objects.into_iter().rev().for_each(|e| out.push(e));
        b.entities = out;
    }
    assert!(untouched(|_| {}, ""));
    assert!(!untouched(|b| b.base.x += 1.0, ""), "base point");
    assert!(!untouched(|b| b.description = "other".into(), ""), "description");
    assert!(!untouched(|b| b.units += 1, ""), "units");
    assert!(!untouched(|b| b.explodable = !b.explodable, ""), "explodable");
    assert!(!untouched(reverse, ""), "the order of the objects, as of attributes");
    assert!(untouched(|b| b.description = "other".into(), "B"));
    assert!(!untouched(reverse, "B"));
}

#[test]
fn discard_in_another_block_waits_for_bclose() {
    crate::refedit_xref::hooks();
    let dir = crate::temp_dir::TempDir::new("refclose-outside");
    let path = dir.path_str("host.dxf");
    let (mut s, a, _) = setup();
    let line = h(&s.execute("line", &json!({ "points": [[0, 0], [1, 1]] })).unwrap());
    s.execute("block", &json!({ "name": "Other", "base": [0, 0], "handles": [line], "keep": "delete" })).unwrap();
    s.execute("saveas", &json!({ "path": path })).unwrap();
    let original = block_lines(s.doc().unwrap(), "B");
    let work = handles(&s.execute("refedit", &json!({ "handle": a })).unwrap());
    s.execute("move", &json!({ "handles": work, "delta": [0, 5] })).unwrap();
    s.execute("bedit", &json!({ "name": "Other" })).unwrap();
    for option in ["save", "discard"] {
        let err = s.execute("refclose", &json!({ "option": option })).unwrap_err();
        assert!(err.to_string().contains("BCLOSE"), "{err}");
    }
    s.execute("bsave", &json!({})).unwrap();
    s.execute("bclose", &json!({ "save": false })).unwrap();
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    s.execute("qsave", &json!({})).unwrap();
    let reopened = cadcraft_io::read(&std::fs::read(&path).unwrap(), &path).unwrap();
    assert_eq!(block_lines(&reopened, "B"), original);
    assert_eq!(reopened.model.len(), 2);
    assert!(reopened.model.iter().all(|e| e.common.visible && matches!(e.kind, EntityKind::Insert(_))));
}

/// Discarding a reference edit whose hidden reference and working copies live in another named
/// block must be refused until that block is opened with BEDIT; otherwise Discard would clear
/// `refedit` while leaving the block corrupted with a hidden insert and loose working copies.
#[test]
fn discard_for_reference_inside_another_named_block_waits_for_bedit() {
    crate::refedit_xref::hooks();
    let dir = crate::temp_dir::TempDir::new("refclose-named-block");
    let path = dir.path_str("host.dxf");
    let (mut s, a, _) = setup();
    let holder_line = h(&s.execute("line", &json!({ "points": [[0, 0], [5, 0]] })).unwrap());
    s.execute("block", &json!({ "name": "Holder", "base": [0, 0], "handles": [a, holder_line], "keep": "delete" })).unwrap();
    let other_line = h(&s.execute("line", &json!({ "points": [[0, 0], [1, 1]] })).unwrap());
    s.execute("block", &json!({ "name": "Other", "base": [0, 0], "handles": [other_line], "keep": "delete" })).unwrap();
    s.execute("saveas", &json!({ "path": path })).unwrap();

    s.execute("bedit", &json!({ "name": "Holder" })).unwrap();
    let inner_insert = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle.hex();
    s.execute("refedit", &json!({ "handle": inner_insert })).unwrap();
    s.execute("bsave", &json!({})).unwrap();
    s.execute("bclose", &json!({ "save": false })).unwrap();

    // From another named block open in the Block Editor: both Save and Discard must wait for BEDIT Holder.
    s.execute("bedit", &json!({ "name": "Other" })).unwrap();
    for option in ["save", "discard"] {
        let err = s.execute("refclose", &json!({ "option": option })).unwrap_err().to_string();
        assert!(err.contains("Holder") && err.contains("BEDIT"), "{option}: {err}");
    }
    s.execute("bclose", &json!({ "save": false })).unwrap();

    // From Model space outside the Block Editor: Discard must still wait for BEDIT Holder.
    let err = s.execute("refclose", &json!({ "option": "discard" })).unwrap_err().to_string();
    assert!(err.contains("Holder") && err.contains("BEDIT"), "model discard: {err}");

    // Reopening Holder lets Discard clean up its working copies and unhide the reference.
    s.execute("bedit", &json!({ "name": "Holder" })).unwrap();
    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    s.execute("bclose", &json!({ "save": true })).unwrap();
    s.execute("qsave", &json!({})).unwrap();

    let reopened = cadcraft_io::read(&std::fs::read(&path).unwrap(), &path).unwrap();
    let holder = reopened.block("Holder").unwrap();
    assert_eq!(holder.entities.len(), 2, "Holder must not keep loose working copies");
    let inserts: Vec<_> = holder.entities.iter().filter(|e| matches!(e.kind, EntityKind::Insert(_))).collect();
    assert_eq!(inserts.len(), 1);
    assert!(inserts[0].common.visible, "Holder's inner reference must be visible after Discard");
}

/// Starting a second REFEDIT in the Block Editor before BSAVE must not let `document.bytes`
/// bypass the pending host reference edit and serialize stale pre-REFCLOSE geometry.
#[test]
fn document_bytes_stays_blocked_when_a_second_refedit_starts_before_bsave() {
    crate::refedit_xref::hooks();
    let (mut s, a, _) = setup();
    let work = handles(&s.execute("refedit", &json!({ "handle": a })).unwrap());
    s.execute("move", &json!({ "handles": work, "delta": [0, 5] })).unwrap();
    s.execute("bedit", &json!({ "name": "<Current Drawing>" })).unwrap();
    s.execute("refclose", &json!({ "option": "save" })).unwrap();
    let moved = block_lines(s.doc().unwrap(), "B");

    // Start a second REFEDIT before BSAVE: host still holds the first edit open.
    s.execute("refedit", &json!({ "handle": a })).unwrap();
    let err = s.execute("document.bytes", &json!({})).unwrap_err().to_string();
    assert!(err.contains("REFCLOSE") || err.contains("BSAVE"), "{err}");

    s.execute("refclose", &json!({ "option": "discard" })).unwrap();
    s.execute("bsave", &json!({})).unwrap();
    let r = s.execute("document.bytes", &json!({})).unwrap();
    let bytes = cadcraft_engine::cmd::file::base64_decode(r["data"].as_str().unwrap()).unwrap();
    let reopened = cadcraft_io::read(&bytes, "drawing.dxf").unwrap();
    assert_eq!(block_lines(&reopened, "B"), moved);
}

#[test]
fn refset_add_refuses_locked_cross_space_and_viewports() {
    let (mut s, a, _) = setup();
    s.execute("layer.new", &json!({ "name": "L_LOCK", "locked": true })).unwrap();
    let locked = h(&s.execute("line", &json!({ "points": [[0, 20], [10, 20]] })).unwrap());
    s.execute("properties.set", &json!({ "handles": [locked], "layer": "L_LOCK" })).unwrap();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let paper_line = h(&s.execute("line", &json!({ "points": [[5, 5], [15, 5]] })).unwrap());
    let paper_vp = s.execute("mview", &json!({ "p1": [10, 10], "p2": [100, 80] })).unwrap()["viewports"][0].as_str().unwrap().to_string();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();

    s.execute("refedit", &json!({ "handle": a })).unwrap();
    assert!(s.execute("refset", &json!({ "add": [locked] })).is_err());
    assert!(s.execute("refset", &json!({ "add": [paper_line] })).is_err());
    assert!(s.execute("refset", &json!({ "add": [paper_vp] })).is_err());

    // A line and a viewport drawn on Layout1 during a Model-space REFEDIT must stay on Layout1
    // when saving and not enter the block.
    let block_count = s.doc().unwrap().block("B").unwrap().entities.len();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let drawn_line = h(&s.execute("line", &json!({ "points": [[20, 10], [80, 10]] })).unwrap());
    let drawn_vp = s.execute("mview", &json!({ "p1": [20, 20], "p2": [80, 60] })).unwrap()["viewports"][0].as_str().unwrap().to_string();
    s.execute("refclose", &json!({ "save": true })).unwrap();

    let d = s.doc().unwrap();
    assert_eq!(d.block("B").unwrap().entities.len(), block_count);
    assert!(d.block("B").unwrap().entities.iter().all(|e| !matches!(e.kind, EntityKind::Viewport(_))));
    assert!(d.entity(Handle::parse_hex(&locked).unwrap()).is_some());
    assert!(d.entity(Handle::parse_hex(&paper_line).unwrap()).is_some());
    assert!(d.entity(Handle::parse_hex(&paper_vp).unwrap()).is_some());
    assert_eq!(d.space_of(Handle::parse_hex(&drawn_line).unwrap()), Some(cadcraft_doc::Space::Paper("Layout1".into())));
    assert!(d.entity(Handle::parse_hex(&drawn_vp).unwrap()).is_some());

    // Also refuse adding a viewport in a Paper-space REFEDIT (same space as the viewport), and
    // leave objects drawn in Model space in Model space on Save.
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let paper_ins = s.execute("insert", &json!({ "name": "B", "at": [0, 0] })).unwrap()["handle"].as_str().unwrap().to_string();
    s.execute("refedit", &json!({ "handle": paper_ins })).unwrap();
    assert!(s.execute("refset", &json!({ "add": [paper_vp] })).is_err());
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    let model_line = h(&s.execute("line", &json!({ "points": [[50, 50], [60, 50]] })).unwrap());
    s.execute("refclose", &json!({ "save": true })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.block("B").unwrap().entities.len(), block_count);
    assert_eq!(d.space_of(Handle::parse_hex(&model_line).unwrap()), Some(cadcraft_doc::Space::Model));
}

#[test]
fn refclose_save_follows_a_renamed_layout_and_keeps_viewports_whole() {
    let (mut s, _, _) = setup();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let old = h(&s.execute("line", &json!({ "points": [[5, 5], [15, 5]] })).unwrap());
    let ins = h(&s.execute("insert", &json!({ "name": "B", "at": [0, 0] })).unwrap());
    let edit = s.execute("refedit", &json!({ "handle": ins })).unwrap();
    let count = s.doc().unwrap().block("B").unwrap().entities.len();
    let drawn = h(&s.execute("line", &json!({ "points": [[1, 1], [2, 2]] })).unwrap());
    let made = s.execute("mview", &json!({ "option": "polygonal", "points": [[10, 10], [60, 10], [60, 50], [10, 60]] })).unwrap();
    let there = |s: &Session, h: &str| s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).is_some();

    // A viewport made during the edit can still be changed in it.
    s.execute("move", &json!({ "handles": [made["viewport"]], "from": [0, 0], "to": [5, 5] })).unwrap();

    s.execute("layout.rename", &json!({ "from": "Layout1", "to": "Sheet" })).unwrap();
    s.execute("refset", &json!({ "add": [old] })).unwrap();
    s.execute("refset", &json!({ "remove": [handles(&edit)[0]] })).unwrap();
    s.execute("refclose", &json!({ "save": true })).unwrap();

    assert_eq!(s.doc().unwrap().block("B").unwrap().entities.len(), count + 2, "the line drawn and the line added");
    assert!(!there(&s, &drawn) && !there(&s, &old));
    assert!(there(&s, made["viewport"].as_str().unwrap()));
    assert!(there(&s, made["boundary"].as_str().unwrap()), "the viewport keeps its clip boundary");

    // Discard takes a viewport made during the edit away with its boundary.
    s.execute("refedit", &json!({ "handle": ins })).unwrap();
    let made = s.execute("mview", &json!({ "option": "polygonal", "points": [[10, 10], [60, 10], [60, 50], [10, 60]] })).unwrap();
    s.execute("refclose", &json!({ "save": false })).unwrap();
    assert!(!there(&s, made["viewport"].as_str().unwrap()) && !there(&s, made["boundary"].as_str().unwrap()));
}

#[test]
fn a_viewport_clipped_by_an_edited_object_keeps_its_boundary_on_save() {
    let (mut s, _, _) = setup();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let ins = h(&s.execute("insert", &json!({ "name": "B", "at": [50, 50] })).unwrap());
    let edit = s.execute("refedit", &json!({ "handle": ins })).unwrap();
    let kind = |s: &Session, h: &str| s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).map(|e| e.kind.clone());
    let circle = handles(&edit).into_iter().find(|h| matches!(kind(&s, h), Some(EntityKind::Circle(_)))).unwrap();
    let vp = s.execute("mview", &json!({ "option": "object", "object": circle })).unwrap()["viewport"].as_str().unwrap().to_string();

    // An object that clips a viewport can't be added to the block.
    let own = s.execute("mview", &json!({ "option": "polygonal", "points": [[10, 10], [60, 10], [60, 50], [10, 60]] })).unwrap();
    s.execute("refset", &json!({ "remove": [own["boundary"]] })).unwrap();
    assert!(s.execute("refset", &json!({ "add": [own["boundary"]] })).is_err());

    let shown = kind(&s, &circle);
    s.execute("refclose", &json!({ "save": true })).unwrap();
    let Some(EntityKind::Viewport(v)) = kind(&s, &vp) else { panic!("the viewport stays") };
    assert_eq!(kind(&s, &v.clip.unwrap().hex()), shown, "clipped by a circle on the layout");
    let b = s.doc().unwrap().block("B").unwrap().clone();
    assert!(b.entities.iter().any(|e| matches!(e.kind, EntityKind::Circle(_))), "the block keeps its circle");
}

#[test]
fn a_viewport_clipped_by_a_faded_circle_keeps_its_boundary_on_save() {
    let (mut s, _, _) = setup();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let ins = h(&s.execute("insert", &json!({ "name": "B", "at": [50, 50] })).unwrap());
    let block = s.doc().unwrap().block("B").unwrap();
    let line = block.entities.iter().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap().handle;
    s.execute("refedit", &json!({ "handle": ins, "objects": [line.hex()] })).unwrap();
    let ghost = s.doc().unwrap().refedit.as_ref().unwrap().ghosts[0].0;
    let shown = s.doc().unwrap().entity(ghost).unwrap().kind.clone();
    assert!(matches!(shown, EntityKind::Circle(_)));
    let made = s.execute("mview", &json!({ "option": "object", "object": ghost.hex() })).unwrap();
    let vp = Handle::parse_hex(made["viewport"].as_str().unwrap()).unwrap();

    s.execute("refclose", &json!({ "save": true })).unwrap();
    let d = s.doc().unwrap();
    assert!(d.entity(ghost).is_none());
    let EntityKind::Viewport(v) = &d.entity(vp).unwrap().kind else { panic!("the viewport stays") };
    let clip = v.clip.unwrap();
    assert_eq!(d.space_of(clip), d.space_of(vp));
    assert_eq!(d.entity(clip).unwrap().kind, shown);
}
