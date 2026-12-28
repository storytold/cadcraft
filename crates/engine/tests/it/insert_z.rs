//! INSERT and MINSERT place the reference, and its attributes, at the height of the insertion
//! point: typed, snapped, or given in JSON, as POINT keeps it.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Space};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_engine::snap::{self, mode};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

/// Block `B`: a line from the origin and, at (1, 0), the attribute `TAG`.
fn session() -> Session {
    let mut s = Session::new();
    let made = |r: Value| r["handle"].as_str().unwrap().to_string();
    let line = made(s.execute("line", &json!({ "points": [[0, 0], [2, 0]] })).map(|r| json!({ "handle": r["handles"][0] })).unwrap());
    let tag = made(s.execute("attdef", &json!({ "tag": "TAG", "default": "v", "at": [1, 0] })).unwrap());
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [line, tag], "keep": "delete" })).unwrap();
    s
}

/// Each reference's insertion point and its attributes' heights.
fn references(s: &Session) -> Vec<(Vec3, Vec<f64>)> {
    s.doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some((i.insert, i.attribs.iter().map(|a| a.text.insert.z).collect())),
            _ => None,
        })
        .collect()
}

fn one_at(s: &Session, at: (f64, f64, f64)) {
    assert_eq!(references(s), vec![(Vec3::new(at.0, at.1, at.2), vec![at.2])], "{:?}", s.log);
}

#[test]
fn a_typed_insertion_point_keeps_its_height() {
    for script in ["-INSERT B 1000,1000,100 1 1 0 v\n", "-INSERT B S 1 R 0 1000,1000,100 v\n", "-INSERT B X 1 Y 1 Z 1 1000,1000,100 0 v\n"] {
        let mut s = session();
        s.script(script).unwrap();
        one_at(&s, (1000.0, 1000.0, 100.0));
    }
}

/// The scale and rotation can be picked as points: theirs is not the reference's height.
#[test]
fn points_given_for_scale_and_rotation_do_not_move_the_reference_in_height() {
    let mut s = session();
    // X and Y by the opposite corner, Z by a distance, the rotation by a direction.
    s.script("-INSERT B 10,10,7 XYZ 12,13,50 10,14,60 10,20,90 v\n").unwrap();
    let found = references(&s);
    assert_eq!(found.len(), 1, "{:?}", s.log);
    assert_eq!((found[0].0.z, found[0].1.clone()), (7.0, vec![7.0]), "{:?}", s.log);
}

#[test]
fn minsert_keeps_the_height() {
    let mut s = session();
    s.script("MINSERT B 1000,1000,100 1 1 0 2 2 5 5 v\n").unwrap();
    one_at(&s, (1000.0, 1000.0, 100.0));
}

#[test]
fn an_exploded_insert_keeps_the_height() {
    let mut s = session();
    s.script("-INSERT *B 1000,1000,100 1 0\n").unwrap();
    let z: Vec<(f64, f64)> =
        s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some((l.a.z, l.b.z)) } else { None }).collect();
    assert_eq!(z, vec![(100.0, 100.0)], "{:?}", s.log);
}

/// In a UCS above the world plane, the reference lies where a POINT typed the same way lies.
#[test]
fn a_raised_ucs_places_the_reference_where_a_point_typed_alike_lies() {
    let mut s = session();
    s.execute("ucs", &json!({ "origin": [0, 0, 50] })).unwrap();
    s.script("POINT 10,10,3\n-INSERT B 10,10,3 1 1 0 v\n").unwrap();
    let point = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Point(p) = &e.kind { Some(p.p.z) } else { None }).unwrap();
    assert_eq!(point, 53.0);
    one_at(&s, (10.0, 10.0, 53.0));
}

/// A block whose base point is raised: that point lands on the insertion point, as EXPLODE draws it.
#[test]
fn attributes_count_their_height_from_the_blocks_base_point() {
    let mut s = session();
    let d = s.doc_mut().unwrap();
    let mut b = (*d.blocks["B"]).clone();
    b.base = Vec3::new(0.0, 0.0, 2.0);
    d.blocks.insert("B".into(), Arc::new(b));
    s.execute("insert", &json!({ "name": "B", "at": [0, 0, 10], "scale": 3 })).unwrap();
    // 10 + (0 - 2) * 3.
    assert_eq!(references(&s), vec![(Vec3::new(0.0, 0.0, 10.0), vec![4.0])]);
}

#[test]
fn json_at_takes_a_height() {
    for cmd in ["insert", "minsert"] {
        let mut s = session();
        s.execute(cmd, &json!({ "name": "B", "at": [1000, 1000, 100] })).unwrap();
        one_at(&s, (1000.0, 1000.0, 100.0));
    }
    let mut s = session();
    assert!(s.execute("insert", &json!({ "name": "B", "at": [0, 0, "high"] })).is_err());
    assert_eq!(references(&s), vec![]);
}

/// `file` defines its block in the drawing, so the point and the scale are checked first.
#[test]
fn a_refused_point_or_scale_does_not_bring_in_the_file() {
    crate::refedit_xref::hooks();
    let dir = TempDir::new("insert-z-file");
    let mut source = Session::new();
    source.execute("line", &json!({ "points": [[0, 0], [2, 0]] })).unwrap();
    let path = dir.file("part.dxf", cadcraft_io::write_dxf(source.doc().unwrap()));
    for cmd in ["insert", "minsert"] {
        let mut s = session();
        for refused in [json!({ "at": [0, 0, null] }), json!({ "at": [0, 0, 1, 2] }), json!({}), json!({ "at": [0, 0], "scale": 0 })] {
            let mut p = refused.clone();
            p["file"] = json!(path);
            assert!(s.execute(cmd, &p).is_err(), "{cmd} {refused}");
            assert!(s.doc().unwrap().block("part").is_none(), "{cmd} {refused}");
        }
        s.execute(cmd, &json!({ "file": path, "at": [0, 0, 7] })).unwrap();
        assert!(s.doc().unwrap().block("part").is_some());
        assert_eq!(references(&s), vec![(Vec3::new(0.0, 0.0, 7.0), vec![])]);
    }
}

#[test]
fn a_snapped_insertion_point_takes_the_height_of_what_it_snaps_to() {
    let mut s = session();
    s.script("POINT 20,20,75\nZOOM E\n").unwrap();
    s.start("insert").unwrap();
    s.cmdline("B").unwrap();
    let ap = s.pixel_size() * 20.0;
    let hit = snap::osnap(s.doc().unwrap(), &Space::Model, Vec2::new(20.0, 20.0), ap, mode::NOD, None, false).expect("a snap");
    s.input_snapped(hit).unwrap();
    for answer in ["1", "1", "0", "v"] {
        s.cmdline(answer).unwrap();
    }
    one_at(&s, (20.0, 20.0, 75.0));
}

/// A routine's strings are read as typed.
#[test]
fn a_lisp_command_with_a_typed_point_keeps_its_height() {
    let mut s = session();
    s.cmdline("(command \"_.-insert\" \"B\" \"1000,1000,100\" 1 1 0 \"v\")").unwrap();
    one_at(&s, (1000.0, 1000.0, 100.0));
}

/// BLOCKREPLACE places the new block's attributes at the reference's height, as ATTSYNC does.
#[test]
fn blockreplace_keeps_the_attributes_at_the_references_height() {
    let mut s = session();
    let line = s.execute("line", &json!({ "points": [[0, 0], [3, 0]] })).unwrap()["handles"][0].clone();
    let tag = s.execute("attdef", &json!({ "tag": "TAG", "default": "w", "at": [2, 0] })).unwrap()["handle"].clone();
    s.execute("block", &json!({ "name": "C", "base": [0, 0], "handles": [line, tag], "keep": "delete" })).unwrap();
    s.execute("insert", &json!({ "name": "B", "at": [5, 5, 100] })).unwrap();
    s.execute("blockreplace", &json!({ "block": "B", "with": "C", "purge": false })).unwrap();
    one_at(&s, (5.0, 5.0, 100.0));
}

/// ATTSYNC places the attributes from their definitions again: at the reference's height.
#[test]
fn attsync_keeps_the_attributes_at_the_references_height() {
    let mut s = session();
    s.script("-INSERT B 5,5,100 1 1 0 v\n").unwrap();
    s.execute("attsync", &json!({ "name": "B" })).unwrap();
    one_at(&s, (5.0, 5.0, 100.0));
}
