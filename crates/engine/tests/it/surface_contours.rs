//! SURFACECONTOURS draws the contours of a surface made of 3D faces or polyface meshes.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Face3d, LwPolyline, PolyfaceMesh, Space};
use cadcraft_engine::geom::Vec3;
use serde_json::{Value, json};

/// A plane rising to the east, `z = x / 10`, 100 wide, as the corners of its two squares.
fn squares() -> [[Vec3; 4]; 2] {
    [0.0, 50.0].map(|x| [(x, 0.0), (x + 50.0, 0.0), (x + 50.0, 40.0), (x, 40.0)].map(|(x, y)| Vec3::new(x, y, x / 10.0)))
}

fn faces(s: &mut Session) -> Vec<String> {
    squares().map(|corners| s.add_entity(EntityKind::Face3d(Face3d { corners, hidden_edges: 0 })).unwrap().hex()).to_vec()
}

fn mesh(s: &mut Session) -> Vec<String> {
    let m = PolyfaceMesh { vertices: squares().concat(), faces: vec![[1, 2, 3, 4], [5, 6, -7, 8]] };
    vec![s.add_entity(EntityKind::PolyfaceMesh(m)).unwrap().hex()]
}

/// Every polyline with its layer.
fn lines(s: &Session) -> Vec<(String, LwPolyline)> {
    let d = s.doc().unwrap();
    let line = |e: &cadcraft_engine::doc::Entity| match &e.kind {
        EntityKind::LwPolyline(l) => Some((e.common.layer.clone(), l.clone())),
        _ => None,
    };
    d.space(&Space::Model).unwrap().iter().filter_map(|e| line(e)).collect()
}

fn texts(s: &Session) -> Vec<(String, f64)> {
    let d = s.doc().unwrap();
    d.space(&Space::Model)
        .unwrap()
        .iter()
        .filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some((t.value.clone(), t.insert.z)) } else { None })
        .collect()
}

fn assert_contours_of_the_plane(s: &Session) {
    let lines = lines(s);
    assert!(!lines.is_empty());
    for (layer, l) in &lines {
        assert!(l.vertices.iter().all(|v| (v.p.x / 10.0 - l.elevation).abs() < 1e-9), "drawn where the surface has its elevation");
        let ys = || l.vertices.iter().map(|v| v.p.y);
        assert!(ys().fold(f64::MAX, f64::min) < 1e-9 && ys().fold(f64::MIN, f64::max) > 40.0 - 1e-9, "one line right across");
        assert_eq!(layer == "CONTOUR-MAJOR", l.elevation % 4.0 == 0.0, "{layer} at {}", l.elevation);
    }
}

#[test]
fn faces_and_meshes_give_lines_at_their_elevation_on_major_and_minor_layers() {
    for make in [faces, mesh] {
        let mut s = Session::new();
        let mut handles = make(&mut s);
        handles.push(s.execute("line", &json!({ "points": [[0, 0], [5, 5]] })).unwrap()["handles"][0].as_str().unwrap().to_string());
        let r = s.execute("surfacecontours", &json!({ "handles": handles, "interval": 2, "majorEvery": 2, "labelHeight": 3 })).unwrap();
        assert_eq!(r["ignored"], 1, "the line is not part of a surface");
        assert_eq!(r["contours"], lines(&s).len());
        assert_contours_of_the_plane(&s);
        let major = lines(&s).iter().filter(|(layer, _)| layer == "CONTOUR-MAJOR").count();
        assert_eq!(texts(&s).len(), major, "major contours are labelled");
        assert!(texts(&s).iter().all(|(t, z)| t.parse::<f64>() == Ok(*z)));
    }
}

#[test]
fn a_contour_too_short_for_its_label_goes_without() {
    let mut s = Session::new();
    let handles = faces(&mut s);
    // The contours are 40 long: room for a small label, not for one about as long as they are.
    let labels = |s: &mut Session, height: f64| {
        s.execute("surfacecontours", &json!({ "handles": handles, "interval": 1, "labelHeight": height })).unwrap()["labels"].clone()
    };
    assert_ne!(labels(&mut s, 2.0), 0);
    let written = texts(&s).len();
    assert_eq!(labels(&mut s, 40.0), 0);
    assert_eq!(texts(&s).len(), written);
}

#[test]
fn the_prompts_draw_the_same_and_undo_takes_all_of_it_back() {
    let mut s = Session::new();
    faces(&mut s);
    let before = s.doc().unwrap().layers.len();
    for t in ["surfacecontours", "all", "", "2", "2", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(s.active_command_id().is_none());
    assert_contours_of_the_plane(&s);
    assert!(texts(&s).is_empty(), "no labels unless asked for");
    s.cmdline("u").unwrap();
    assert!(lines(&s).is_empty());
    assert_eq!(s.doc().unwrap().layers.len(), before);
}

#[test]
fn a_layer_that_is_there_keeps_its_colour() {
    let mut s = Session::new();
    let handles = faces(&mut s);
    s.execute("layer.new", &json!({ "name": "CONTOUR-MINOR", "color": 3 })).unwrap();
    let color = |s: &Session| s.doc().unwrap().layer("CONTOUR-MINOR").unwrap().color;
    let before = color(&s);
    s.execute("surfacecontours", &json!({ "handles": handles, "interval": 1 })).unwrap();
    assert_eq!(color(&s), before);
}

#[test]
fn bad_input_is_refused_and_draws_nothing() {
    let mut s = Session::new();
    let handles = faces(&mut s);
    let with = |key: &str, v: Value| {
        let mut p = json!({ "handles": handles, "interval": 1 });
        p[key] = v;
        p
    };
    let bad = [
        with("interval", Value::Null),
        with("interval", json!(0)),
        with("interval", json!(-1)),
        with("interval", json!(1e-300)),
        with("majorEvery", json!(0)),
        with("majorEvery", json!(-5)),
        with("labelHeight", json!(-1)),
        with("handles", json!([])),
    ];
    for p in bad {
        assert!(s.execute("surfacecontours", &p).is_err(), "{p}");
        assert!(lines(&s).is_empty(), "{p}");
    }
}
