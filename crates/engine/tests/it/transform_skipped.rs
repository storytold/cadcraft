//! An object kept only as file tags (a 3D solid, a proxy object) cannot be moved, rotated or
//! scaled: the transform commands leave it out of their count and name it in `skipped`, instead
//! of answering as if it had been transformed (#3945).

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Common, Drawing, EntityKind, Handle, RawTag, Space, Unknown};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

/// A drawing with a line and a 3DSOLID kept as tags; their handles.
fn session() -> (Session, String, String) {
    let mut d = Drawing::new_imperial();
    let tags = vec![RawTag { code: 70, value: "1".into() }];
    let solid =
        d.add(&Space::Model, Common::default(), EntityKind::Unknown(Unknown { dxf_type: "3DSOLID".into(), tags, graphics: Vec::new() })).unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "solid.dxf", None);
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let line = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap().handle;
    (s, line.hex(), solid.hex())
}

fn skipped(r: &Value) -> Vec<String> {
    r["skipped"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect()
}

fn unknown_count(s: &Session) -> usize {
    s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Unknown(_))).count()
}

#[test]
fn move_names_the_object_it_could_not_move() {
    let (mut s, line, solid) = session();
    let mark = s.log_mark();
    let r = s.execute("move", &json!({ "handles": [line, solid], "delta": [5, 0] })).unwrap();
    assert_eq!(r["moved"], 1, "{r}");
    assert_eq!(skipped(&r), vec![solid]);
    assert!(s.log_since(mark).iter().any(|l| l.contains("left out")), "{:?}", s.log_since(mark));
}

#[test]
fn rotate_scale_and_copy_name_it_too_and_copy_makes_no_copy_of_it() {
    let (mut s, line, solid) = session();
    for (cmd, p) in
        [("rotate", json!({ "base": [0, 0], "angle": 30 })), ("scale", json!({ "base": [0, 0], "factor": 2 })), ("copy", json!({ "delta": [1, 1] }))]
    {
        let mut p = p;
        p["handles"] = json!([line, solid]);
        let r = s.execute(cmd, &p).unwrap();
        assert_eq!(skipped(&r), vec![solid.clone()], "{cmd}: {r}");
        assert!(!r["handles"].as_array().unwrap().iter().any(|h| *h == json!(solid)), "{cmd}: {r}");
    }
    assert_eq!(unknown_count(&s), 1, "no copy of the object that cannot be transformed");
}

#[test]
fn a_move_of_only_transformable_objects_skips_nothing() {
    let (mut s, line, _) = session();
    let r = s.execute("move", &json!({ "handles": [line], "delta": [5, 0] })).unwrap();
    assert!(skipped(&r).is_empty(), "{r}");
}

#[test]
fn an_array_says_once_that_it_left_the_object_out() {
    let (mut s, line, solid) = session();
    let mark = s.log_mark();
    s.execute("arrayrect", &json!({ "handles": [line, solid], "rows": 2, "cols": 3, "associative": false })).unwrap();
    let notes = s.log_since(mark).iter().filter(|l| l.contains("left out")).count();
    assert_eq!(notes, 1, "{:?}", s.log_since(mark));
    assert_eq!(unknown_count(&s), 1, "no copy of the object that cannot be transformed");
}

/// A paste brings the object along but can't move it to the point: it says so, unless the objects
/// go to their original coordinates anyway.
#[test]
fn a_paste_names_the_object_it_could_not_move() {
    let (mut s, line, solid) = session();
    s.execute("copybase", &json!({ "handles": [line, solid], "base": [0, 0] })).unwrap();
    for (at, stays) in [(json!([5, 0]), 1), (json!([0, 0]), 0)] {
        let mark = s.log_mark();
        let r = s.execute("pasteclip", &json!({ "at": at })).unwrap();
        assert_eq!(r["handles"].as_array().unwrap().len(), 2, "{r}");
        let named = r["not_moved"].as_array().unwrap();
        assert_eq!(named.len(), stays, "{r}");
        for h in named {
            let h = Handle::parse_hex(h.as_str().unwrap()).unwrap();
            assert!(matches!(s.doc().unwrap().entity(h).unwrap().kind, EntityKind::Unknown(_)), "{r}");
        }
        assert_eq!(s.log_since(mark).iter().filter(|l| l.contains("cannot be moved")).count(), stays, "{:?}", s.log_since(mark));
    }
}

/// A drawing file with a line and an arc length dimension kept as read, drawn from block `*D1`.
fn kept_dimension_file(dir: &TempDir) -> String {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let mut d = (**s.state().unwrap().drawing()).clone();
    let mut picture = Block::new("*D1");
    picture.anonymous = true;
    picture.entities = std::mem::take(&mut d.model);
    let line = picture.entities.iter().next().unwrap().kind.clone();
    d.blocks.insert("*D1".into(), Arc::new(picture));
    d.add(&Space::Model, Common::default(), line).unwrap();
    let tags = [(100, "AcDbEntity"), (100, "AcDbDimension"), (2, "*D1"), (100, "AcDbArcDimension")];
    let tags = tags.map(|(code, value)| RawTag { code, value: value.into() }).to_vec();
    d.add(&Space::Model, Common::default(), EntityKind::Unknown(Unknown { dxf_type: "ARC_DIMENSION".into(), tags, graphics: Vec::new() })).unwrap();
    let bytes = cadcraft_io::write(&d, "kept.dxf").unwrap();
    let back = cadcraft_io::read(&bytes, "kept.dxf").unwrap();
    assert_eq!(back.model.iter().filter(|e| matches!(e.kind, EntityKind::Unknown(_))).count(), 1, "the file keeps the dimension as read");
    dir.file("kept.dxf", bytes)
}

/// An IMPORT moved or scaled cannot place an object kept as read: it left an arc length dimension
/// where it was in its own drawing (#5383). It now leaves it out and says so; imported where it
/// was, it comes along.
#[test]
fn an_import_placed_elsewhere_leaves_out_what_it_cannot_move_and_says_so() {
    crate::refedit_xref::hooks();
    let dir = TempDir::new("import-kept-dimension");
    let path = kept_dimension_file(&dir);
    for (p, placed) in
        [(json!({ "path": path, "at": [100, 0] }), true), (json!({ "path": path, "scale": 2 }), true), (json!({ "path": path }), false)]
    {
        let mut s = Session::new();
        let r = s.execute("import", &p).unwrap();
        assert_eq!(unknown_count(&s) == 0, placed, "{p}: {r}");
        assert_eq!(r["skipped"].as_u64().unwrap() > 0, placed, "{p}: {r}");
        assert_eq!(r["message"].as_str().unwrap().contains("left out"), placed, "{p}: {r}");
        assert!(s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Line(_))), "the line comes along: {p}: {r}");
    }
}
