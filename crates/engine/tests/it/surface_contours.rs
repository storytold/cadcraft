//! SURFACECONTOURS draws the contours of a surface made of 3D faces or polyface meshes.

use cadcraft_engine::Session;
use cadcraft_engine::doc::color::Color;
use cadcraft_engine::doc::{EntityKind, Face3d, LwPolyline, PolyfaceMesh, Space};
use cadcraft_engine::geom::Vec3;
use serde_json::{Value, json};

/// A plane rising to the east, `z = x / 10`, 100 wide, as the corners of two strips that every contour
/// crosses, one after the other.
fn strips() -> [[Vec3; 4]; 2] {
    [0.0, 20.0].map(|y| [(0.0, y), (100.0, y), (100.0, y + 20.0), (0.0, y + 20.0)].map(|(x, y)| Vec3::new(x, y, x / 10.0)))
}

fn faces(s: &mut Session) -> Vec<String> {
    strips().map(|corners| s.add_entity(EntityKind::Face3d(Face3d { corners, hidden_edges: 0 })).unwrap().hex()).to_vec()
}

fn mesh(s: &mut Session) -> Vec<String> {
    let m = PolyfaceMesh { vertices: strips().concat(), faces: vec![[1, 2, 3, 4], [5, 6, -7, 8]] };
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
        let expected = if l.elevation % 4.0 == 0.0 { "CONTOUR-MAJOR" } else { "CONTOUR-MINOR" };
        assert_eq!(layer, expected, "at {}", l.elevation);
    }
    let mut levels: Vec<f64> = lines.iter().map(|(_, l)| l.elevation).collect();
    levels.dedup();
    assert_eq!(levels, [2.0, 4.0, 6.0, 8.0, 10.0], "every level above the lowest edge, once");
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
        assert_eq!(r["levels"], 5);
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
    let reported = labels(&mut s, 2.0);
    let written = texts(&s).len();
    assert!(written > 0);
    assert_eq!(reported, written);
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
    assert!(!s.log.iter().any(|l| l.contains("left out")), "{:?}", s.log);
    s.cmdline("u").unwrap();
    assert!(lines(&s).is_empty());
    assert_eq!(s.doc().unwrap().layers.len(), before);
}

#[test]
fn labels_keep_the_decimals_of_the_interval() {
    for (interval, scale) in [(0.25_f64, 1.0), (1.23456789, 1.0), (1e-10, 1e-10), (1000000.5, 1e6)] {
        let mut s = Session::new();
        let corners = strips()[0].map(|v| Vec3::new(v.x, v.y, v.z * scale));
        let h = s.add_entity(EntityKind::Face3d(Face3d { corners, hidden_edges: 0 })).unwrap().hex();
        s.execute("surfacecontours", &json!({ "handles": [h], "interval": interval, "majorEvery": 1, "labelHeight": 0.1 })).unwrap();
        assert!(!texts(&s).is_empty());
        for (t, z) in texts(&s) {
            assert!((t.parse::<f64>().unwrap() - z).abs() < interval.min(1.0) * 1e-9, "{t} for {z}");
        }
    }
}

#[test]
fn a_wrong_answer_is_asked_for_again() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [5, 5]] })).unwrap();
    let prompt = |s: &Session| s.current_prompt().unwrap().message;
    s.cmdline("surfacecontours").unwrap();
    let select = prompt(&s);
    s.cmdline("all").unwrap();
    s.cmdline("").ok();
    assert_eq!(prompt(&s), select, "a line is no surface");
    faces(&mut s);
    s.cmdline("all").unwrap();
    s.cmdline("").unwrap();
    let interval = prompt(&s);
    assert_ne!(interval, select);
    for t in ["0.00000001", "5", "0"] {
        s.cmdline(t).ok();
    }
    assert_eq!(prompt(&s), interval, "far too many levels");
    assert!(lines(&s).is_empty());
    for t in ["2", "2", "0"] {
        s.cmdline(t).unwrap();
    }
    assert_contours_of_the_plane(&s);
    assert!(s.log.iter().any(|l| l.contains("1 selected object left out")), "the line: {:?}", s.log);
}

#[test]
fn leaving_the_space_ends_the_command_before_it_draws_there() {
    let mut s = Session::new();
    faces(&mut s);
    for t in ["surfacecontours", "all", ""] {
        s.cmdline(t).unwrap();
    }
    s.execute("layout", &json!({ "option": "set", "name": "Layout1" })).unwrap();
    s.cmdline("2").unwrap();
    assert!(s.active_command_id().is_none(), "ended by the first answer given in the other space");
    assert!(s.doc().unwrap().layouts.iter().all(|l| !l.entities.iter().any(|e| matches!(e.kind, EntityKind::LwPolyline(_)))));
    assert!(lines(&s).is_empty());
}

#[test]
fn a_layer_that_is_there_keeps_its_colour() {
    let mut s = Session::new();
    let handles = faces(&mut s);
    s.execute("setvar", &json!({ "name": "CECOLOR", "value": "1" })).unwrap();
    s.execute("layer.new", &json!({ "name": "CONTOUR-MINOR", "color": 3 })).unwrap();
    let color = |s: &Session| s.doc().unwrap().layer("CONTOUR-MINOR").unwrap().color;
    let before = color(&s);
    s.execute("surfacecontours", &json!({ "handles": handles, "interval": 1 })).unwrap();
    assert_eq!(color(&s), before);
    let d = s.doc().unwrap();
    let drawn = d.space(&Space::Model).unwrap().iter().filter(|e| matches!(e.kind, EntityKind::LwPolyline(_)));
    assert!(drawn.into_iter().all(|e| e.common.color == Color::ByLayer), "drawn in it, not in the current colour");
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
