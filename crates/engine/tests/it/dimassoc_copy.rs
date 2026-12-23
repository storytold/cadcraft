//! A dimension and the objects copied with it form an independent set.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{AssocSnap, Dimension, EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use serde_json::{Value, json};

fn handle(v: &Value) -> Handle {
    Handle::parse_hex(v.as_str().unwrap()).unwrap()
}

fn draw_pair(s: &mut Session) -> (Handle, Handle) {
    let line = handle(&s.execute("line", &json!({"points":[[2,3],[12,3]]})).unwrap()["handles"][0]);
    let dim = handle(&s.execute("dimlinear", &json!({"object":line.hex(),"at":[7,7]})).unwrap()["handle"]);
    (line, dim)
}

fn drawing() -> (Session, Handle, Handle) {
    let mut s = Session::new();
    let (line, dim) = draw_pair(&mut s);
    (s, line, dim)
}

fn dimension(s: &Session, h: Handle) -> &Dimension {
    let EntityKind::Dimension(dm) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!() };
    dm
}

fn check(s: &Session, line: Handle, dim: Handle) {
    let dm = dimension(s, dim);
    assert_eq!(dm.assoc.len(), 2);
    for link in &dm.assoc {
        assert_eq!(link.handle, line);
    }
    let EntityKind::Line(l) = &s.doc().unwrap().entity(line).unwrap().kind else { panic!() };
    assert!(dm.p13.xy().near(l.a.xy(), 1e-6));
    assert!(dm.p14.xy().near(l.b.xy(), 1e-6));
}

fn shift(s: &mut Session, line: Handle) {
    s.execute("move", &json!({"handles":[line.hex()],"delta":[5,2]})).unwrap();
}

fn copies(s: &mut Session, line: Handle, dim: Handle, n: usize) -> Vec<(Handle, Handle)> {
    let r = s.execute("copy", &json!({"handles":[dim.hex(),line.hex()],"delta":[0,20],"count":n})).unwrap();
    let hs = r["handles"].as_array().unwrap();
    assert_eq!(hs.len(), 2 * n);
    hs.as_chunks::<2>().0.iter().map(|[d, l]| (handle(l), handle(d))).collect()
}

#[test]
fn each_copy_follows_its_own_line_across_undo_and_redo() {
    let (mut s, line, dim) = drawing();
    let pairs = copies(&mut s, line, dim, 3);
    s.undo().unwrap();
    assert!(s.doc().unwrap().entity(pairs[0].1).is_none());
    s.redo().unwrap();
    for &(l, d) in &pairs {
        let before = dimension(&s, d).p13.xy();
        shift(&mut s, l);
        assert!(dimension(&s, d).p13.xy().near(before + Vec2::new(5., 2.), 1e-6));
        check(&s, line, dim);
        for &(other, dm) in &pairs {
            check(&s, other, dm);
        }
    }
    shift(&mut s, line);
    check(&s, line, dim);
    for (l, d) in pairs {
        check(&s, l, d);
    }
}

fn reopened(path: &str) {
    cadcraft_io::dwg_worker::allow_in_process();
    let (mut s, line, dim) = drawing();
    let (l, d) = copies(&mut s, line, dim, 1)[0];

    let bytes = cadcraft_io::write(s.doc().unwrap(), path).unwrap();
    let mut back = Session::new();
    back.open_drawing(cadcraft_io::read(&bytes, path).unwrap(), path, None);
    shift(&mut back, line);
    check(&back, l, d);
    shift(&mut back, l);
    check(&back, l, d);
    check(&back, line, dim);
}

#[test]
fn dxf_reopen() {
    reopened("copy.dxf");
}

#[test]
fn dwg_reopen() {
    reopened("copy.dwg");
}

fn transform_copy(cmd: &str, mut p: Value) {
    let (mut s, line, dim) = drawing();
    p["handles"] = json!([line.hex(), dim.hex()]);
    let r = s.execute(cmd, &p).unwrap();
    let l = handle(&r["handles"][0]);
    let d = handle(&r["handles"][1]);
    shift(&mut s, l);
    check(&s, l, d);
    check(&s, line, dim);
}

#[test]
fn mirrored_copy() {
    transform_copy("mirror", json!({"p1":[0,0],"p2":[0,1],"erase":false}));
}

#[test]
fn rotated_copy() {
    transform_copy("rotate", json!({"base":[0,0],"angle":90,"copy":true}));
}

#[test]
fn scaled_copy() {
    transform_copy("scale", json!({"base":[0,0],"factor":2,"copy":true}));
}

#[test]
fn xy_copy_remaps_once() {
    transform_copy("scale", json!({"base":[0,0],"x":2,"y":3,"copy":true}));
}

#[test]
fn separate_array_items_each_have_their_own_links() {
    let (mut s, line, dim) = drawing();
    s.execute("arrayrect", &json!({"handles":[line.hex(),dim.hex()],"rows":1,"cols":3,"colSpacing":30,"associative":false})).unwrap();
    let mut n = 0;
    for e in s.doc().unwrap().model.iter() {
        if let EntityKind::Dimension(dm) = &e.kind {
            check(&s, dm.assoc[0].handle, e.handle);
            n += 1;
        }
    }
    assert_eq!(n, 3);
}

fn intersect_start(s: &mut Session, dim: Handle) -> Handle {
    let v = handle(&s.execute("line", &json!({"points":[[2,0],[2,10]]})).unwrap()["handles"][0]);
    s.doc_mut()
        .unwrap()
        .modify_entity(dim, |e| {
            let EntityKind::Dimension(dm) = &mut e.kind else { panic!() };
            dm.assoc[0].snap = AssocSnap::Intersection { other: v };
        })
        .unwrap();
    v
}

#[test]
fn xy_copy_drops_an_intersection_without_its_second_line() {
    let (mut s, line, dim) = drawing();
    let v = intersect_start(&mut s, dim);
    let r = s.execute("scale", &json!({"handles":[dim.hex(),line.hex()],"base":[0,0],"x":2,"y":3,"copy":true})).unwrap();
    let d = handle(&r["handles"][0]);
    let l = handle(&r["handles"][1]);
    let dm = dimension(&s, d);
    assert_eq!(dm.assoc.len(), 1);
    assert_eq!(dm.assoc[0].handle, l);
    assert_eq!(dm.assoc[0].snap, AssocSnap::End);
    assert_eq!(dimension(&s, dim).assoc[0].snap, AssocSnap::Intersection { other: v });
}

#[test]
fn grip_stretch_copy_follows_its_own_line() {
    let (mut s, line, dim) = drawing();
    let r = s.execute("grip.stretch", &json!({"grips":[[dim.hex(),0]],"handles":[line.hex(),dim.hex()],"delta":[-2,0],"copy":true})).unwrap();
    let d = handle(&r["handles"][0]);
    let l = handle(&r["handles"][1]);
    check(&s, l, d);
    shift(&mut s, l);
    check(&s, l, d);
    check(&s, line, dim);
    shift(&mut s, line);
    check(&s, l, d);
}

#[test]
fn intersection_names_both_copied_lines() {
    let (mut s, line, dim) = drawing();
    let v = intersect_start(&mut s, dim);
    let r = s.execute("copy", &json!({"handles":[line.hex(),dim.hex(),v.hex()],"delta":[0,20]})).unwrap();
    let hs = &r["handles"];
    let d = handle(&hs[1]);
    let other = handle(&hs[2]);
    let a = &dimension(&s, d).assoc[0];
    assert_eq!(a.handle, handle(&hs[0]));
    assert_eq!(a.snap, AssocSnap::Intersection { other });
    shift(&mut s, other);
    assert!(dimension(&s, d).p13.xy().near(Vec2::new(7., 23.), 1e-6));
    assert_eq!(dimension(&s, dim).assoc[0].snap, AssocSnap::Intersection { other: v });
}

#[test]
fn dimension_alone_keeps_the_commands_existing_policy() {
    let (mut s, line, dim) = drawing();
    let r = s.execute("copy", &json!({"handles":[dim.hex()],"delta":[0,20]})).unwrap();
    let copy = handle(&r["handles"][0]);
    assert_eq!(dimension(&s, copy).assoc, dimension(&s, dim).assoc);
    let r = s.execute("scale", &json!({"handles":[dim.hex()],"base":[0,0],"x":2,"y":3,"copy":true})).unwrap();
    assert!(dimension(&s, handle(&r["handles"][0])).assoc.is_empty());
    check(&s, line, dim);
}

fn sheet() -> (Session, Handle, Handle) {
    let mut s = Session::new();
    s.new_drawing(true);
    s.execute("layout.set", &json!({"name":"Layout1"})).unwrap();
    let (line, dim) = draw_pair(&mut s);
    (s, line, dim)
}

fn copy_sheet(s: &mut Session) -> (Handle, Handle) {
    s.execute("layout.copy", &json!({"from":"Layout1","to":"Copy"})).unwrap();
    let store = &s.doc().unwrap().layout("Copy").unwrap().entities;
    let line = store.iter().find(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.y == l.b.y)).unwrap();
    let dim = store.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap();
    (line.handle, dim.handle)
}

#[test]
fn layout_copy_keeps_moves_on_their_own_sheet() {
    let (mut s, line, dim) = sheet();
    let (l, d) = copy_sheet(&mut s);
    shift(&mut s, line);
    check(&s, line, dim);
    assert_eq!(dimension(&s, d).p13.xy(), Vec2::new(2., 3.));
    check(&s, l, d);
    s.execute("layout.set", &json!({"name":"Copy"})).unwrap();
    shift(&mut s, l);
    check(&s, l, d);
    check(&s, line, dim);
    s.undo().unwrap();
    check(&s, l, d);
    assert_eq!(dimension(&s, d).p13.xy(), Vec2::new(2., 3.));
    s.redo().unwrap();
    check(&s, l, d);
    assert_eq!(dimension(&s, d).p13.xy(), Vec2::new(7., 5.));
}

#[test]
fn layout_copy_remaps_dimension_and_viewport_clip_together() {
    let (mut s, _, _) = sheet();
    let v = s.execute("mview", &json!({"option":"polygonal","points":[[20,10],[90,10],[60,70]]})).unwrap();
    let (line, dim) = copy_sheet(&mut s);
    s.execute("layout.set", &json!({"name":"Copy"})).unwrap();
    s.execute("layout.delete", &json!({"name":"Layout1"})).unwrap();
    shift(&mut s, line);
    let store = &s.doc().unwrap().layout("Copy").unwrap().entities;
    let clip = store
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Viewport(v) => v.clip,
            _ => None,
        })
        .expect("copied viewport clip");
    assert_ne!(clip, handle(&v["boundary"]));
    assert!(store.iter().any(|e| e.handle == clip && matches!(e.kind, EntityKind::LwPolyline(_))));
    check(&s, line, dim);
    assert_eq!(dimension(&s, dim).p13.xy(), Vec2::new(7., 5.));
}

#[test]
fn layout_copy_remaps_both_intersection_sources_across_undo() {
    let (mut s, line, dim) = sheet();
    let v = intersect_start(&mut s, dim);
    let (l, d) = copy_sheet(&mut s);
    s.undo().unwrap();
    assert!(s.doc().unwrap().layout("Copy").is_none());
    s.redo().unwrap();
    let store = &s.doc().unwrap().layout("Copy").unwrap().entities;
    let other = store.iter().find(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.x == l.b.x)).unwrap().handle;
    check(&s, l, d);
    assert_eq!(dimension(&s, d).assoc[0].snap, AssocSnap::Intersection { other });
    s.execute("layout.set", &json!({"name":"Copy"})).unwrap();
    shift(&mut s, other);
    assert_eq!(dimension(&s, d).p13.xy(), Vec2::new(7., 3.));
    check(&s, line, dim);
    assert_eq!(dimension(&s, dim).assoc[0].snap, AssocSnap::Intersection { other: v });
}

fn reopened_sheet(path: &str) {
    cadcraft_io::dwg_worker::allow_in_process();
    let (mut s, line, dim) = sheet();
    let (l, d) = copy_sheet(&mut s);
    let bytes = cadcraft_io::write(s.doc().unwrap(), path).unwrap();
    let mut back = Session::new();
    back.open_drawing(cadcraft_io::read(&bytes, path).unwrap(), path, None);
    back.execute("layout.set", &json!({"name":"Copy"})).unwrap();
    shift(&mut back, l);
    assert_eq!(dimension(&back, d).p13.xy(), Vec2::new(7., 5.));
    check(&back, l, d);
    check(&back, line, dim);
}

#[test]
fn layout_copy_dxf_reopen() {
    reopened_sheet("copy.dxf");
}

#[test]
fn layout_copy_dwg_reopen() {
    reopened_sheet("copy.dwg");
}
