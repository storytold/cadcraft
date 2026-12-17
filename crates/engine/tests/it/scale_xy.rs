use cadcraft_engine::{Session, doc::EntityKind, geom::Vec2};
use serde_json::json;

fn all(s: &Session) -> Vec<String> {
    s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect()
}

fn apply(s: &mut Session, copy: bool) {
    s.execute("scale", &json!({"handles":all(s),"base":[0,0],"x":2,"y":3,"copy":copy})).unwrap();
}

fn lengths(s: &Session) -> Vec<f64> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.a.xy().dist(l.b.xy())) } else { None }).collect()
}

#[test]
fn copy_cancel_and_undo() {
    let mut s = Session::new();
    s.cmdline("LINE 0,0 4,0 4,5").unwrap();
    s.cmdline("").unwrap();
    for (keyword, cancel) in [("XY", true), ("X", false)] {
        for input in ["SCALE", "ALL", "", "1,1", "Copy", keyword, "2"] {
            s.cmdline(input).unwrap();
        }
        assert_eq!(lengths(&s), [4., 5.]);
        if cancel {
            s.cancel();
        } else {
            s.cmdline("3").unwrap();
        }
    }
    assert_eq!(lengths(&s), [4., 5., 8., 15.]);
    s.undo().unwrap();
    assert_eq!(lengths(&s), [4., 5.]);
}

#[test]
fn rotated_ucs_and_elliptical_arc_endpoints() {
    let mut s = Session::new();
    s.execute("arc", &json!({"center":[1,2],"radius":4,"start":0,"end":90})).unwrap();
    s.execute("ucs", &json!({"option":"z","angle":90})).unwrap();
    apply(&mut s, false);
    let EntityKind::Ellipse(e) = &s.doc().unwrap().model.iter().next().unwrap().kind else { panic!() };
    let at = |t: f64| e.center.xy() + e.major.xy() * t.cos() + e.major.xy().perp() * (e.ratio * t.sin());
    assert!(at(e.start).near(Vec2::new(15., 4.), 1e-8));
    assert!(at(e.end).near(Vec2::new(3., 12.), 1e-8));
}

#[test]
fn measurement_changes_but_label_height_does_not() {
    let mut s = Session::new();
    s.execute("text", &json!({"at":[3,4],"height":2,"text":"Label"})).unwrap();
    s.execute("dimlinear", &json!({"p1":[0,0],"p2":[10,0],"at":[5,5]})).unwrap();
    apply(&mut s, false);
    let mut entities = s.doc().unwrap().model.iter();
    let EntityKind::Text(t) = &entities.next().unwrap().kind else { panic!() };
    assert_eq!(t.insert.xy(), Vec2::new(6., 12.));
    assert_eq!(t.height, 2.);
    let EntityKind::Dimension(d) = &entities.next().unwrap().kind else { panic!() };
    assert_eq!(d.measurement, 20.);
}

#[test]
fn hatches_follow_only_their_sources() {
    for copy in [false, true] {
        let mut s = Session::new();
        let h = s.execute("rectang", &json!({"p1":[0,0],"p2":[10,5]})).unwrap()["handle"].clone();
        for assoc in [true, false] {
            s.execute("hatch", &json!({"handles":[h],"associative":assoc,"pattern":"SOLID"})).unwrap();
        }
        apply(&mut s, copy);
        let mut fills: Vec<_> = s
            .doc()
            .unwrap()
            .model
            .iter()
            .filter_map(|e| {
                let EntityKind::Hatch(f) = &e.kind else { return None };
                let x = f.loops[0].vertices.iter().map(|v| v.p.x).fold(0.0, f64::max);
                Some((f.associative, x))
            })
            .collect();
        fills.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        if copy {
            assert_eq!(fills, [(false, 10.), (true, 10.), (true, 20.)]);
        } else {
            assert_eq!(fills, [(false, 10.), (true, 20.)]);
        }
    }
}

#[test]
fn block_axes_and_atomic_rejection() {
    let mut s = Session::new();
    s.execute("circle", &json!({"center":[0,0],"radius":1})).unwrap();
    s.execute("block", &json!({"name":"B","base":[0,0],"handles":all(&s),"keep":"delete"})).unwrap();
    s.execute("insert", &json!({"name":"B","at":[1,2],"rotation":90})).unwrap();
    apply(&mut s, false);
    let EntityKind::Insert(i) = &s.doc().unwrap().model.iter().last().unwrap().kind else { panic!() };
    assert_eq!(i.insert.xy(), Vec2::new(2., 6.));
    assert_eq!(i.scale.xy(), Vec2::new(3., 2.));
    s.execute("insert", &json!({"name":"B","at":[0,0],"rotation":30})).unwrap();
    let before: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
    for y in [0., -1., 3.] {
        assert!(s.execute("scale", &json!({"handles":all(&s),"base":[0,0],"x":2,"y":y})).is_err());
        assert!(s.doc().unwrap().model.iter().map(|e| &e.kind).eq(&before));
    }
}

#[test]
fn unselected_dimension_follows_line_and_undo() {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name":"DIMASSOC","value":2})).unwrap();
    let line = s.execute("line", &json!({"points":[[0,0],[10,0]]})).unwrap();
    s.execute("dimlinear", &json!({"p1":[0,0],"p2":[10,0],"at":[5,4]})).unwrap();
    s.execute("scale", &json!({"handles":line["handles"],"base":[0,0],"x":2,"y":3})).unwrap();
    let measurement = |s: &Session| {
        let EntityKind::Dimension(d) = &s.doc().unwrap().model.iter().last().unwrap().kind else { panic!() };
        d.measurement
    };
    assert_eq!(measurement(&s), 20.);
    s.undo().unwrap();
    assert_eq!(measurement(&s), 10.);
}

#[test]
fn circle_and_fill_become_elliptical_and_stay_linked() {
    let mut s = Session::new();
    let c = s.execute("circle", &json!({"center":[0,0],"radius":5})).unwrap();
    s.execute("hatch", &json!({"handles":[c["handle"]],"associative":true,"pattern":"SOLID"})).unwrap();
    apply(&mut s, false);
    let entities = &s.doc().unwrap().model;
    let EntityKind::Ellipse(e) = &entities.iter().find(|o| matches!(o.kind, EntityKind::Ellipse(_))).unwrap().kind else { panic!() };
    assert!((e.major.xy().len() - 15.).abs() < 1e-9);
    assert!((e.ratio - 2. / 3.).abs() < 1e-9);
    let EntityKind::Hatch(h) = &entities.iter().find(|o| matches!(o.kind, EntityKind::Hatch(_))).unwrap().kind else { panic!() };
    assert!(h.associative && h.loops[0].vertices.len() > 4);
}
