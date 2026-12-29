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

// A point through SCALE XY about the origin in a UCS turned 45 degrees.
fn xy45(p: (f64, f64), x: f64, y: f64) -> (f64, f64) {
    let (s, c) = std::f64::consts::FRAC_PI_4.sin_cos();
    let (u, v) = (c * p.0 + s * p.1, -s * p.0 + c * p.1);
    let (u, v) = (u * x, v * y);
    (c * u - s * v, s * u + c * v)
}

fn assert_same_corners(vs: &[cadcraft_engine::geom::PolyVertex], want: &[(f64, f64)]) {
    for w in want {
        assert!(
            vs.iter().any(|v| (v.p.x - w.0).abs() < 1e-6 && (v.p.y - w.1).abs() < 1e-6),
            "{w:?} missing in {:?}",
            vs.iter().map(|v| v.p).collect::<Vec<_>>()
        );
    }
    for v in vs {
        assert!(want.iter().any(|w| (v.p.x - w.0).abs() < 1e-6 && (v.p.y - w.1).abs() < 1e-6), "{:?} is not a corner", v.p);
    }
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
fn stretching_a_block_measures_ordinates_along_the_same_axes_as_scale_xy() {
    // Both features are on their measured axis, so after stretching, the full
    // distance to the datum is still the ordinate. X and Y now tilt differently.
    for typed in ["*10,10 x *5,15", "*-10,10 y *-5,15"] {
        let mut s = Session::new();
        s.execute("ucs", &json!({"option":"z","angle":45})).unwrap();
        s.cmdline(&format!("dimordinate {typed}")).unwrap();
        s.execute("ucs", &json!({"option":"world"})).unwrap();
        s.execute("block", &json!({"name":"B","base":[0,0],"handles":all(&s),"keep":"retain"})).unwrap();
        s.execute("scale", &json!({"handles":all(&s),"base":[0,0],"x":2,"y":1})).unwrap();
        let ins = s.execute("insert", &json!({"name":"B","at":[0,0],"scale":[2,1]})).unwrap();
        s.execute("explode", &json!({"handles":[ins["handle"]]})).unwrap();

        let d = s.doc().unwrap();
        let values: Vec<_> = d
            .model
            .iter()
            .filter_map(|e| {
                let EntityKind::Dimension(dm) = &e.kind else { return None };
                Some(cadcraft_engine::render::dimension_in(d, dm).measurement)
            })
            .collect();
        let want = Vec2::new(20., 10.).len();
        assert_eq!(values.len(), 2);
        assert!((values[0] - want).abs() < 1e-9, "SCALE XY {typed}: {values:?} instead of {want}");
        assert!((values[1] - want).abs() < 1e-9, "EXPLODE {typed}: {values:?} instead of {want}");
    }
}

#[test]
fn exploding_a_block_keeps_the_ordinate_on_its_measured_axis() {
    // At the SCALE XY limits a tiny turn becomes 45 degrees after stretching.
    let tiny = 1e-12_f64.to_degrees();
    for (axis, turn, rotation, sx, sy, want) in
        [("x", 0., 90, 0., 1., 0.), ("x", 90., 0, 1., 0., 0.), ("y", 0., 90, 1., 0., 0.), ("x", tiny, 0, 1e-6, 1e6, (3e-6 + 7e6) / 2f64.sqrt())]
    {
        let mut s = Session::new();
        s.execute("ucs", &json!({"option":"z","angle":turn})).unwrap();
        s.cmdline(&format!("dimordinate *3,7 {axis} *3,10")).unwrap();
        s.execute("ucs", &json!({"option":"world"})).unwrap();
        s.execute("block", &json!({"name":"B","base":[0,0],"handles":all(&s),"keep":"delete"})).unwrap();
        let ins = s.execute("insert", &json!({"name":"B","at":[0,0],"rotation":rotation})).unwrap();
        // A file can carry a zero scale even though SCALE XY refuses it.
        let h = s.doc().unwrap().model.iter().next().unwrap().handle;
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Insert(i) = &mut e.kind {
                    i.scale.x = sx;
                    i.scale.y = sy;
                }
            })
            .unwrap();
        s.execute("explode", &json!({"handles":[ins["handle"]]})).unwrap();
        let d = s.doc().unwrap();
        let EntityKind::Dimension(dm) = &d.model.iter().next().unwrap().kind else { panic!() };
        let value = cadcraft_engine::render::dimension_in(d, dm).measurement;
        assert!((value - want).abs() < 1e-9 * want.max(1.), "{axis} at {turn}: {value} instead of {want}");
    }
}

#[test]
fn ncopy_keeps_a_collapsed_ordinate_at_zero_in_nested_blocks() {
    // The inner turn puts the measured axis along Y, which the outer scale erases.
    for (axis, turn) in [("x", 30), ("y", -60)] {
        let mut s = Session::new();
        s.execute("ucs", &json!({"option":"z","angle":turn})).unwrap();
        s.cmdline(&format!("dimordinate *3,7 {axis} *3,10")).unwrap();
        s.execute("ucs", &json!({"option":"world"})).unwrap();
        for (name, rotation) in [("Inner", 60), ("Outer", 30)] {
            s.execute("block", &json!({"name":name,"base":[0,0],"handles":all(&s),"keep":"delete"})).unwrap();
            s.execute("insert", &json!({"name":name,"at":[0,0],"rotation":rotation})).unwrap();
        }
        let h = s.doc().unwrap().model.iter().next().unwrap().handle;
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                let EntityKind::Insert(i) = &mut e.kind else { panic!() };
                i.scale.y = 0.;
            })
            .unwrap();
        s.execute("ncopy", &json!({"handle":h.hex()})).unwrap();
        let d = s.doc().unwrap();
        let dm = d.model.iter().find_map(|e| if let EntityKind::Dimension(dm) = &e.kind { Some(dm) } else { None }).unwrap();
        let value = cadcraft_engine::render::dimension_in(d, dm).measurement;
        assert!(value.abs() < 1e-9, "NCOPY {axis}: {value} instead of zero");
    }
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

#[test]
fn copied_hatch_tracks_the_new_ellipse_only() {
    let mut s = Session::new();
    let c = s.execute("circle", &json!({"center":[0,0],"radius":5})).unwrap();
    s.execute("hatch", &json!({"handles":[c["handle"]],"associative":true,"pattern":"SOLID"})).unwrap();
    apply(&mut s, true);
    let d = s.doc().unwrap();
    let ellipse = d.model.iter().find(|e| matches!(e.kind, EntityKind::Ellipse(_))).unwrap().handle;
    let mut count = 0;
    for e in d.model.iter() {
        let EntityKind::Hatch(h) = &e.kind else { continue };
        count += 1;
        assert!(h.associative);
        let l = &h.loops[0];
        if l.sources == [ellipse] {
            assert!(l.vertices.len() > 4);
            for v in &l.vertices {
                assert_eq!(v.bulge, 0.);
                assert!(((v.p.x / 10.).powi(2) + (v.p.y / 15.).powi(2) - 1.).abs() < 1e-7);
            }
        } else {
            assert_eq!(l.sources[0].hex(), c["handle"]);
            assert_eq!(l.vertices.len(), 2);
        }
    }
    assert_eq!(count, 2);
    assert!(d.model.iter().any(|e| matches!(&e.kind,EntityKind::Hatch(h) if h.loops[0].sources==[ellipse])));
}

#[test]
fn fix_prevents_conversion_but_allows_copy() {
    let mut s = Session::new();
    let c = s.execute("circle", &json!({"center":[2,3],"radius":5})).unwrap();
    s.execute("gcfix", &json!({"h1":c["handle"]})).unwrap();
    let p = json!({"handles":[c["handle"]],"base":[0,0],"x":2,"y":3});
    assert!(s.execute("scale", &p).is_err());
    assert!(matches!(&s.doc().unwrap().model.iter().next().unwrap().kind, EntityKind::Circle(_)));
    apply(&mut s, true);
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Ellipse(_))));
}

#[test]
fn dimension_keeps_the_converted_circle_center() {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name":"DIMASSOC","value":2})).unwrap();
    let c = s.execute("circle", &json!({"center":[10,0],"radius":2})).unwrap();
    s.execute("dimlinear", &json!({"p1":[0,0],"p2":[10,0],"at":[5,4]})).unwrap();
    for x in [2., 3.] {
        s.execute("scale", &json!({"handles":[c["handle"]],"base":[0,0],"x":x,"y":1})).unwrap();
        let dm = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Dimension(d) = &e.kind { Some(d) } else { None }).unwrap();
        assert!(dm.assoc.iter().any(|a| a.point == "p14"));
        assert_eq!(dm.measurement, if x == 2. { 20. } else { 60. });
    }
}

#[test]
fn dimension_keeps_both_arc_endpoints() {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name":"DIMASSOC","value":2})).unwrap();
    let a = s.execute("arc", &json!({"center":[0,0],"radius":4,"start":0,"end":90})).unwrap();
    s.execute("dimaligned", &json!({"p1":[4,0],"p2":[0,4],"at":[8,8]})).unwrap();
    s.execute("scale", &json!({"handles":[a["handle"]],"base":[0,0],"x":2,"y":3})).unwrap();
    let dm = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Dimension(d) = &e.kind { Some(d) } else { None }).unwrap();
    assert_eq!(dm.assoc.len(), 2);
    assert!(dm.p13.xy().near(Vec2::new(8., 0.), 1e-8));
    assert!(dm.p14.xy().near(Vec2::new(0., 12.), 1e-8));
}

#[test]
fn circular_dimensions_cannot_silently_lose_their_measurements() {
    for cmd in ["dimdiameter", "dimradius", "dimarc"] {
        let mut s = Session::new();
        s.execute("setvar", &json!({"name":"DIMASSOC","value":2})).unwrap();
        let curve = if cmd == "dimarc" { "arc" } else { "circle" };
        let h = s.execute(curve, &json!({"center":[0,0],"radius":5,"start":0,"end":90})).unwrap()["handle"].clone();
        s.execute(cmd, &json!({"handle":h,"at":[8,8]})).unwrap();
        let before: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
        let mut p = json!({"handles":[h],"base":[0,0],"x":2,"y":1});
        assert!(s.execute("scale", &p).is_err(), "{cmd}");
        p["copy"] = json!(true);
        p["handles"] = json!(all(&s));
        assert!(s.execute("scale", &p).is_err());
        assert_eq!(before, s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect::<Vec<_>>());
        p["handles"] = json!([h]);
        s.execute("scale", &p).unwrap();
        assert!(matches!(s.doc().unwrap().model.iter().last().unwrap().kind, EntityKind::Ellipse(_)));
    }
}

#[test]
fn thick_circle_and_arc_are_refused_for_unequal_factors() {
    let mut s = Session::new();
    s.execute("circle", &json!({"center":[0,0],"radius":5})).unwrap();
    s.execute("arc", &json!({"center":[0,0],"radius":4,"start":0,"end":90})).unwrap();
    let hs: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    for h in hs {
        s.doc_mut().unwrap().modify_entity(h, |e| e.common.thickness = 5.0).unwrap();
    }
    let before: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
    for copy in [false, true] {
        let p = json!({"handles":all(&s),"base":[0,0],"x":2,"y":1,"copy":copy});
        assert!(s.execute("scale", &p).is_err(), "copy {copy}");
        assert_eq!(before, s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect::<Vec<_>>());
    }
    // Equal factors keep the circle, and its thickness.
    s.execute("scale", &json!({"handles":all(&s),"base":[0,0],"x":2,"y":2})).unwrap();
    assert!(s.doc().unwrap().model.iter().all(|e| e.common.thickness == 5.0 && !matches!(e.kind, EntityKind::Ellipse(_))));
}

#[test]
fn radius_constraint_blocks_conversion_in_place() {
    let mut s = Session::new();
    let c = s.execute("circle", &json!({"center":[0,0],"radius":5})).unwrap();
    s.execute("dcradius", &json!({"h1":c["handle"],"value":5})).unwrap();
    assert!(s.execute("scale", &json!({"handles":[c["handle"]],"base":[0,0],"x":2,"y":1})).is_err());
    assert_eq!(s.doc().unwrap().constraints.len(), 1);
}

#[test]
fn isolated_fill_is_reported_and_copy_maps_pattern_origin() {
    let mut s = Session::new();
    let c = s.execute("circle", &json!({"center":[0,0],"radius":5})).unwrap();
    s.execute("hatch", &json!({"handles":[c["handle"]],"associative":true,"pattern":"ANSI31"})).unwrap();
    let h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle;
    let r = s.execute("scale", &json!({"handles":[h.hex()],"base":[1,2],"x":2,"y":3})).unwrap();
    assert_eq!(r["skipped"], json!([h.hex()]));
    let origin = |s: &Session, copy: bool| {
        s.doc()
            .unwrap()
            .model
            .iter()
            .find_map(|e| match &e.kind {
                EntityKind::Hatch(f) if (e.handle != h) == copy => Some(f.origin),
                _ => None,
            })
            .unwrap()
    };
    let p = origin(&s, false);
    s.execute("scale", &json!({"handles":all(&s),"base":[1,2],"x":2,"y":3,"copy":true})).unwrap();
    assert_eq!(origin(&s, true), Vec2::new(2. * p.x - 1., 3. * p.y - 4.));
    assert_eq!(origin(&s, false), p);
    s.undo().unwrap();
    s.execute("scale", &json!({"handles":[c["handle"]],"base":[1,2],"x":2,"y":3})).unwrap();
    assert_eq!(origin(&s, false), Vec2::new(2. * p.x - 1., 3. * p.y - 4.));
    s.undo().unwrap();
    assert_eq!(origin(&s, false), p);
}

#[test]
fn failed_hatch_trace_creates_no_copies() {
    let mut s = Session::new();
    let c = s.execute("circle", &json!({"center":[0,0],"radius":5})).unwrap();
    s.execute("hatch", &json!({"handles":[c["handle"]],"associative":true,"pattern":"SOLID"})).unwrap();
    let h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle;
    s.cmdline("LINE 0,0 4,0").unwrap();
    s.cmdline("").unwrap();
    let line = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap().handle;
    // Simulate a stale imported boundary pointing to an open line.
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            let EntityKind::Hatch(fill) = &mut e.kind else { panic!() };
            fill.loops[0].sources = vec![line];
        })
        .unwrap();
    let before = all(&s);
    let err = s.execute("scale", &json!({"handles":before,"base":[0,0],"x":2,"y":1,"copy":true})).unwrap_err();
    assert!(err.to_string().contains("rebuild"));
    assert_eq!(before, all(&s));
}

#[test]
fn equal_xy_factors_still_preserve_text_height() {
    let mut s = Session::new();
    s.execute("text", &json!({"at":[3,4],"height":2,"text":"Label"})).unwrap();
    s.execute("scale", &json!({"handles":all(&s),"base":[0,0],"x":2,"y":2})).unwrap();
    let EntityKind::Text(t) = &s.doc().unwrap().model.iter().next().unwrap().kind else { panic!() };
    assert_eq!(t.insert.xy(), Vec2::new(6., 8.));
    assert_eq!(t.height, 2.);
}
#[test]
fn unselected_hatch_follows_rotated_ucs_scale() {
    let mut s = Session::new();
    let r = s.execute("rectang", &json!({"p1":[0,0],"p2":[10,5]})).unwrap();
    s.execute(
        "hatch",
        &json!({
            "handles":[r["handle"]],
            "associative":true,
            "pattern":"SOLID"
        }),
    )
    .unwrap();

    s.execute("ucs", &json!({"option":"z","angle":45})).unwrap();
    s.execute(
        "scale",
        &json!({
            "handles":[r["handle"]],
            "base":[0,0],
            "x":10,
            "y":0.1
        }),
    )
    .unwrap();

    let d = s.doc().unwrap();
    let h = d.model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).unwrap();

    assert!(h.associative);
    assert_eq!(h.loops.len(), 1);
    assert_eq!(h.loops[0].sources[0].hex(), r["handle"]);

    let v = &h.loops[0].vertices;
    let area: f64 = v.iter().zip(v.iter().cycle().skip(1)).map(|(a, b)| a.p.x * b.p.y - b.p.x * a.p.y).sum();

    assert!((area.abs() * 0.5 - 50.).abs() < 1e-7);
    assert_same_corners(v, &[(0., 0.), (10., 0.), (10., 5.), (0., 5.)].map(|p| xy45(p, 10., 0.1)));
}

#[test]
fn partial_hatch_boundary_scale_keeps_pattern_origin() {
    let mut s = Session::new();
    let outer = s
        .execute(
            "rectang",
            &json!({
                "p1":[0,0],"p2":[20,20]
            }),
        )
        .unwrap();
    let inner = s
        .execute(
            "rectang",
            &json!({
                "p1":[8,8],"p2":[12,12]
            }),
        )
        .unwrap();

    s.execute(
        "hatch",
        &json!({
            "handles":[outer["handle"],inner["handle"]],
            "associative":true,
            "pattern":"ANSI31"
        }),
    )
    .unwrap();

    let origin = |s: &Session| {
        s.doc()
            .unwrap()
            .model
            .iter()
            .find_map(|e| {
                if let EntityKind::Hatch(h) = &e.kind {
                    assert!(h.associative);
                    assert_eq!(h.loops.len(), 2);
                    Some(h.origin)
                } else {
                    None
                }
            })
            .unwrap()
    };

    let before = origin(&s);

    s.execute(
        "scale",
        &json!({
            "handles":[inner["handle"]],
            "base":[10,10],
            "x":2,
            "y":3
        }),
    )
    .unwrap();

    assert_eq!(origin(&s), before);
    s.undo().unwrap();
    assert_eq!(origin(&s), before);
}
#[test]
fn overlapping_hatch_keeps_correct_face_after_rotated_scale() {
    let mut s = Session::new();

    let a = s
        .execute(
            "rectang",
            &json!({
                "p1":[0,0],"p2":[10,10]
            }),
        )
        .unwrap();

    let b = s
        .execute(
            "rectang",
            &json!({
                "p1":[8,-2],"p2":[12,2]
            }),
        )
        .unwrap();

    s.execute(
        "hatch",
        &json!({
            "points":[[9,1]],
            "associative":true,
            "pattern":"SOLID"
        }),
    )
    .unwrap();

    let corners = |s: &Session, want: &[(f64, f64)]| {
        let h = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).unwrap();
        assert_same_corners(&h.loops[0].vertices, want);
    };
    let area = |s: &Session| {
        let h = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).unwrap();

        assert!(h.associative);
        assert_eq!(h.loops.len(), 1);
        assert_eq!(h.loops[0].sources.len(), 2);

        let v = &h.loops[0].vertices;
        let sum: f64 = v.iter().zip(v.iter().cycle().skip(1)).map(|(a, b)| a.p.x * b.p.y - b.p.x * a.p.y).sum();

        sum.abs() * 0.5
    };

    assert!((area(&s) - 4.).abs() < 1e-7);

    s.execute(
        "ucs",
        &json!({
            "option":"z","angle":45
        }),
    )
    .unwrap();

    s.execute(
        "scale",
        &json!({
            "handles":[a["handle"],b["handle"]],
            "base":[0,0],
            "x":10,
            "y":0.1
        }),
    )
    .unwrap();

    assert!((area(&s) - 4.).abs() < 1e-7);
    corners(&s, &[(8., 0.), (10., 0.), (10., 2.), (8., 2.)].map(|p| xy45(p, 10., 0.1)));

    s.undo().unwrap();
    assert!((area(&s) - 4.).abs() < 1e-7);
    corners(&s, &[(8., 0.), (10., 0.), (10., 2.), (8., 2.)]);
}

#[test]
fn clipped_viewport_and_boundary_reject_scale_xy() {
    let mut s = Session::new();
    s.new_drawing(true);
    s.execute("layout.set", &json!({"name":"Layout1"})).unwrap();

    let r = s
        .execute(
            "mview",
            &json!({
                "option":"polygonal",
                "points":[[10,10],[110,10],[110,60],[60,60],[60,110],[10,110]]
            }),
        )
        .unwrap();

    let viewport = r["viewport"].as_str().unwrap();
    let boundary = r["boundary"].as_str().unwrap();

    let snapshot = |s: &Session| format!("{:?}", s.doc().unwrap().layout("Layout1").unwrap().entities.iter().collect::<Vec<_>>());

    let before = snapshot(&s);

    for copy in [false, true] {
        for handle in [boundary, viewport] {
            assert!(
                s.execute(
                    "scale",
                    &json!({
                        "handles":[handle],
                        "base":[0,0],
                        "x":2,
                        "y":3,
                        "copy":copy
                    })
                )
                .is_err()
            );

            assert_eq!(snapshot(&s), before);
        }
    }
}

#[test]
fn rotated_linear_dimension_follows_scaled_axis() {
    let mut s = Session::new();
    s.execute("dimlinear", &json!({"p1":[0,0],"p2":[10,10],"at":[0,15],"rotation":45})).unwrap();
    s.execute("scale", &json!({"handles":all(&s),"base":[0,0],"x":2,"y":1})).unwrap();
    let EntityKind::Dimension(d) = &s.doc().unwrap().model.iter().next().unwrap().kind else { panic!() };
    assert!((d.measurement - d.p13.xy().dist(d.p14.xy())).abs() < 1e-8);
}

#[test]
fn invalid_xy_copy_leaves_originals_unchanged() {
    let mut s = Session::new();
    s.execute("line", &json!({"points":[[0,0],[10,10]]})).unwrap();
    let before = lengths(&s);
    assert!(s.execute("scale", &json!({"handles":all(&s),"base":[0,0],"x":2,"y":3,"copy":"true"})).is_err());
    assert_eq!(lengths(&s), before);
}

#[test]
fn aligned_blocks_accept_extreme_xy_factors() {
    for (ucs, rotation) in [(0, 90), (30, 120), (30, 30)] {
        let mut s = Session::new();
        s.execute("circle", &json!({"center":[0,0],"radius":1})).unwrap();
        s.execute("block", &json!({"name":"B","base":[0,0],"handles":all(&s),"keep":"delete"})).unwrap();
        s.execute("insert", &json!({"name":"B","at":[0,0],"rotation":rotation})).unwrap();
        s.execute("ucs", &json!({"option":"z","angle":ucs})).unwrap();
        s.execute("scale", &json!({"handles":all(&s),"base":[0,0],"x":1e6,"y":1e-6})).unwrap();
        let EntityKind::Insert(i) = &s.doc().unwrap().model.iter().last().unwrap().kind else { panic!() };
        let (sx, sy) = if rotation == ucs { (1e6, 1e-6) } else { (1e-6, 1e6) };
        assert!((i.scale.x / sx - 1.0).abs() < 1e-10);
        assert!((i.scale.y / sy - 1.0).abs() < 1e-10);
    }
}

#[test]
fn excessive_associative_hatch_copy_is_atomic() {
    let mut s = Session::new();
    let c = s.execute("circle", &json!({"center":[0,0],"radius":5})).unwrap();
    for _ in 0..1001 {
        s.execute("hatch", &json!({"handles":[c["handle"]],"associative":true,"pattern":"SOLID"})).unwrap();
    }
    let before: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
    assert_eq!(before.len(), 1002);
    assert!(s.execute("scale", &json!({"handles":all(&s),"base":[0,0],"x":2,"y":3,"copy":true})).is_err());
    assert!(s.doc().unwrap().model.iter().map(|e| &e.kind).eq(&before));
}

#[test]
fn interactive_xy_uses_immediate_hatch_snapshot() {
    let mut s = Session::new();
    let c = s.execute("circle", &json!({"center":[0,0],"radius":5})).unwrap();
    s.execute("hatch", &json!({"handles":[c["handle"]],"associative":true,"pattern":"SOLID"})).unwrap();

    for input in ["SCALE", "ALL", "", "0,0", "XY", "2"] {
        s.cmdline(input).unwrap();
    }

    s.execute("scale", &json!({"handles":[c["handle"]],"base":[0,0],"x":0.5,"y":0.5})).unwrap();

    s.cmdline("2").unwrap();

    let d = s.doc().unwrap();
    let circle = d.model.iter().find_map(|e| if let EntityKind::Circle(c) = &e.kind { Some(c) } else { None }).unwrap();
    let fill = d.model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).unwrap();
    assert!((circle.radius - 5.0).abs() < 1e-8);
    assert!(fill.associative);
    assert!(!fill.loops[0].sources.is_empty());
    for v in &fill.loops[0].vertices {
        assert!((v.p.len() - 5.0).abs() < 1e-6);
    }
}

#[test]
fn xy_refuses_a_base_z_that_is_not_a_number() {
    let mut s = Session::new();
    s.execute("line", &json!({"points":[[0,0],[4,0]]})).unwrap();
    let before: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
    assert!(s.execute("scale", &json!({"handles":all(&s),"base":[2,3,"1"],"x":2,"y":3})).is_err());
    assert!(s.doc().unwrap().model.iter().map(|e| &e.kind).eq(&before));
    s.execute("scale", &json!({"handles":all(&s),"base":[2,3,1],"x":2,"y":3})).unwrap();
}

#[test]
fn oblique_extension_angle_follows_the_matrix() {
    let mut s = Session::new();
    s.execute("dimlinear", &json!({"p1":[0,0],"p2":[10,0],"at":[5,5]})).unwrap();
    s.execute("dimedit", &json!({"handles":all(&s),"mode":"oblique","angle":45})).unwrap();
    s.execute("scale", &json!({"handles":all(&s),"base":[0,0],"x":2,"y":1})).unwrap();
    let EntityKind::Dimension(d) = &s.doc().unwrap().model.iter().next().unwrap().kind else { panic!() };
    let a = d.marks.oblique.unwrap().to_degrees();
    assert!((a - 26.565051177).abs() < 1e-6, "{a}");
}

#[test]
fn unattached_circular_dimension_is_refused_for_unequal_factors() {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name":"DIMASSOC","value":1})).unwrap();
    let c = s.execute("circle", &json!({"center":[0,0],"radius":5})).unwrap();
    s.execute("dimradius", &json!({"handle":c["handle"],"at":[8,8]})).unwrap();
    let before: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
    for copy in [false, true] {
        assert!(s.execute("scale", &json!({"handles":all(&s),"base":[0,0],"x":2,"y":1,"copy":copy})).is_err());
        assert!(s.doc().unwrap().model.iter().map(|e| &e.kind).eq(&before));
    }
    s.execute("scale", &json!({"handles":all(&s),"base":[0,0],"x":2,"y":2})).unwrap();
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(&e.kind, EntityKind::Dimension(d) if d.measurement == 10.)));
}

#[test]
fn interactive_xy_refills_a_hatch_whose_boundary_a_prompt_edit_changed() {
    cadcraft_engine::cmd::file::set_entity_codec(cadcraft_engine::cmd::file::EntityCodec {
        groups: cadcraft_io::entity_groups,
        entity: cadcraft_io::entity_from_groups,
    });
    let mut s = Session::new();
    let a = s.execute("circle", &json!({"center":[0,0],"radius":5})).unwrap();
    s.execute("hatch", &json!({"handles":[a["handle"]],"associative":true,"pattern":"SOLID"})).unwrap();
    let b = s.execute("circle", &json!({"center":[40,0],"radius":5})).unwrap();
    s.execute("hatch", &json!({"handles":[b["handle"]],"associative":true,"pattern":"SOLID"})).unwrap();
    let hatch_near = |s: &Session, x: f64| {
        let d = s.doc().unwrap();
        d.model
            .iter()
            .find_map(|e| {
                if let EntityKind::Hatch(h) = &e.kind { h.loops[0].vertices.iter().all(|v| (v.p.x - x).abs() < 20.).then(|| h.clone()) } else { None }
            })
            .unwrap()
    };
    let bh = b["handle"].as_str().unwrap();
    for input in [
        "SCALE".to_string(),
        "5,0".to_string(),
        String::new(),
        format!(r#"(progn (setq d (entget (handent "{bh}"))) (entmod (subst (cons 40 7.0) (assoc 40 d) d)) '(0 0))"#),
    ] {
        s.cmdline(&input).unwrap();
    }
    for input in ["XY", "2", "3"] {
        s.cmdline(input).unwrap();
    }
    let EntityKind::Circle(circle) = &s.doc().unwrap().entity(cadcraft_engine::doc::Handle::parse_hex(bh).unwrap()).unwrap().kind else { panic!() };
    assert_eq!(circle.radius, 7.);
    let fill = hatch_near(&s, 40.);
    assert!(fill.associative);
    for v in &fill.loops[0].vertices {
        assert!((v.p.dist(Vec2::new(40., 0.)) - 7.).abs() < 1e-6);
    }
}

#[test]
fn in_place_xy_refuses_to_unlink_a_hatch_whose_gap_would_open() {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name":"HPGAPTOL","value":1})).unwrap();
    for pts in [[[0.0, 0.0], [9.5, 0.0]], [[10.0, 0.0], [10.0, 10.0]], [[10.0, 10.0], [0.0, 10.0]], [[0.0, 10.0], [0.0, 0.5]]] {
        s.execute("line", &json!({"points":pts})).unwrap();
    }
    let lines = all(&s);
    s.execute("hatch", &json!({"points":[[5,5]],"associative":true,"pattern":"SOLID"})).unwrap();
    let snapshot = |s: &Session| s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect::<Vec<_>>();
    let linked = |s: &Session| s.doc().unwrap().model.iter().any(|e| matches!(&e.kind, EntityKind::Hatch(h) if h.associative));
    assert!(linked(&s));
    let before = snapshot(&s);
    // The unselected hatch would lose its link: the gaps grow to 1.5 against a tolerance of 1.
    assert!(s.execute("scale", &json!({"handles":lines,"base":[0,0],"x":3,"y":1})).is_err());
    assert_eq!(snapshot(&s), before);
    assert!(linked(&s));
    // Gaps that stay within the tolerance keep the link.
    s.execute("scale", &json!({"handles":lines,"base":[0,0],"x":1.2,"y":1})).unwrap();
    assert!(linked(&s));
}

#[test]
fn copies_keep_the_selection_draw_order_with_a_hatch_behind_other_objects() {
    // A solid associative hatch with a line and a text drawn over it.
    let plan = || {
        let mut s = Session::new();
        let r = s.execute("rectang", &json!({"p1":[0,0],"p2":[10,5]})).unwrap()["handle"].clone();
        s.execute("hatch", &json!({"handles":[r],"associative":true,"pattern":"SOLID"})).unwrap();
        s.execute("line", &json!({"points":[[1,1],[9,1]]})).unwrap();
        s.execute("text", &json!({"at":[2,2],"height":1,"text":"Label"})).unwrap();
        s
    };
    fn order(s: &Session) -> Vec<String> {
        s.doc().unwrap().model.iter().map(|e| e.kind.dxf_name().to_string()).collect()
    }
    let mut plain = plan();
    let originals = order(&plain);
    plain.execute("scale", &json!({"handles":all(&plain),"base":[0,0],"factor":2,"copy":true})).unwrap();
    assert_eq!(order(&plain), [originals.clone(), originals.clone()].concat(), "plain SCALE Copy keeps the order");

    for (x, y) in [(2, 3), (2, 2)] {
        let mut by_params = plan();
        by_params.execute("scale", &json!({"handles":all(&by_params),"base":[0,0],"x":x,"y":y,"copy":true})).unwrap();
        let mut by_prompts = plan();
        for input in ["SCALE", "ALL", "", "0,0", "Copy", "XY", &x.to_string(), &y.to_string()] {
            by_prompts.cmdline(input).unwrap();
        }
        for s in [&by_params, &by_prompts] {
            assert_eq!(order(s), order(&plain), "factors {x}, {y}");
            // The copied hatch still follows the copied boundary, wherever it is in the order.
            let copies: Vec<_> = s.doc().unwrap().model.iter().skip(originals.len()).collect();
            let fill = copies.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).unwrap();
            assert!(fill.associative);
            let sources: Vec<_> = fill.loops.iter().flat_map(|l| &l.sources).collect();
            let rectangle = copies.iter().find(|e| matches!(e.kind, EntityKind::LwPolyline(_))).unwrap().handle;
            assert!(!sources.is_empty() && sources.iter().all(|src| **src == rectangle), "{sources:?} vs {rectangle:?}");
        }
    }
}
