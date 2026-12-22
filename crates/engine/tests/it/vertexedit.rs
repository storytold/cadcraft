use cadcraft_engine::{
    Session,
    doc::{EntityKind, Handle},
};
use serde_json::{Value, json};
fn handle(v: &Value) -> Handle {
    Handle::parse_hex(v["handle"].as_str().or_else(|| v["handles"][0].as_str()).unwrap()).unwrap()
}
#[test]
fn vertex_window_only_changes_selected_objects_and_undo_restores() {
    let mut s = Session::new();
    let a = handle(&s.execute("line", &json!({"points":[[0,0],[10,0]]})).unwrap());
    let b = handle(&s.execute("line", &json!({"points":[[0,1],[10,1]]})).unwrap());
    let r = s.execute("vertexedit", &json!({"handles":[a.hex()],"first":[9,-2],"second":[11,2],"delta":[5,0]})).unwrap();
    assert_eq!(r["vertices"], 1);
    let EntityKind::Line(line) = &s.doc().unwrap().entity(a).unwrap().kind else { panic!() };
    assert_eq!((line.a.x, line.b.x), (0.0, 15.0));
    let EntityKind::Line(line) = &s.doc().unwrap().entity(b).unwrap().kind else { panic!() };
    assert_eq!(line.b.x, 10.0);
    s.execute("undo", &json!({})).unwrap();
    let EntityKind::Line(line) = &s.doc().unwrap().entity(a).unwrap().kind else { panic!() };
    assert_eq!(line.b.x, 10.0);
}
#[test]
fn interactive_vertexedit_keeps_the_original_selection() {
    use cadcraft_engine::{Input, geom::Vec2};
    let mut s = Session::new();
    let h = handle(&s.execute("line", &json!({"points":[[0,0],[10,0]]})).unwrap());
    s.set_selection(vec![h]);
    s.cmdline("vertexedit").unwrap();
    for p in [Vec2::new(9.0, -1.0), Vec2::new(11.0, 1.0)] {
        s.input(Input::Point(p)).unwrap();
    }
    s.input(Input::Enter).unwrap();
    s.input(Input::Point(Vec2::ZERO)).unwrap();
    s.input(Input::Point(Vec2::new(2.0, 0.0))).unwrap();
    let EntityKind::Line(line) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!() };
    assert_eq!((line.a.x, line.b.x), (0.0, 12.0));
}

#[test]
fn vertexedit_toggle_adds_and_removes_before_confirming() {
    use cadcraft_engine::{Input, geom::Vec2};
    let mut s = Session::new();
    let h = handle(&s.execute("line", &json!({"points":[[0,0],[10,0]]})).unwrap());
    s.set_selection(vec![h]);
    s.cmdline("vertexedit").unwrap();
    assert_eq!(s.running.as_ref().unwrap().machine.vertex_markers(&s).len(), 2);
    for p in [Vec2::new(-1.0, -1.0), Vec2::new(1.0, 1.0)] {
        s.input(Input::Point(p)).unwrap();
    }
    for p in [Vec2::new(10.0, 0.0), Vec2::ZERO] {
        s.input(Input::Keyword("Toggle".into())).unwrap();
        s.input(Input::Point(p)).unwrap();
    }
    let markers = s.running.as_ref().unwrap().machine.vertex_markers(&s);
    assert_eq!(markers, vec![(Vec2::ZERO, false), (Vec2::new(10.0, 0.0), true)]);
    s.input(Input::Enter).unwrap();
    s.input(Input::Point(Vec2::ZERO)).unwrap();
    s.input(Input::Point(Vec2::new(2.0, 0.0))).unwrap();
    let EntityKind::Line(line) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!() };
    assert_eq!((line.a.x, line.b.x), (0.0, 12.0));
}

#[test]
fn vertexedit_windows_accumulate_and_escape_preserves_geometry() {
    use cadcraft_engine::{Input, geom::Vec2};
    let mut s = Session::new();
    let h = handle(&s.execute("line", &json!({"points":[[0,0],[10,0]]})).unwrap());
    s.set_selection(vec![h]);
    s.cmdline("vertexedit").unwrap();
    for (x, y) in [(-1.0, -1.0), (1.0, 1.0), (9.0, -1.0), (11.0, 1.0)] {
        s.input(Input::Point(Vec2::new(x, y))).unwrap();
    }
    assert!(s.running.as_ref().unwrap().machine.vertex_markers(&s).iter().all(|(_, selected)| *selected));
    s.input(Input::Cancel).unwrap();
    let EntityKind::Line(line) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!() };
    assert_eq!((line.a.x, line.b.x), (0.0, 10.0));
}

#[test]
fn explicit_indices_validate_the_whole_selection_before_moving_shared_endpoints() {
    let mut s = Session::new();
    let a = handle(&s.execute("line", &json!({"points":[[0,0],[10,0]]})).unwrap());
    let b = handle(&s.execute("line", &json!({"points":[[10,0],[20,0]]})).unwrap());
    let edit = |s: &mut Session, vertices| s.execute("vertexedit", &json!({"handles":[a.hex()], "vertices":vertices, "delta":[2,1]}));
    let end = json!({"handle":a.hex(),"index":1});
    for invalid in [json!({"handle":b.hex(),"index":0}), json!({"handle":a.hex(),"index":2})] {
        assert!(edit(&mut s, json!([end, invalid])).is_err());
    }
    let result = edit(&mut s, json!([end, end])).unwrap();
    assert_eq!(result["vertices"], 1);
    let doc = s.doc().unwrap();
    let EntityKind::Line(first) = &doc.entity(a).unwrap().kind else { panic!() };
    let EntityKind::Line(neighbor) = &doc.entity(b).unwrap().kind else { panic!() };
    assert_eq!((first.b.x, first.b.y), (12., 1.));
    assert_eq!((neighbor.a.x, neighbor.a.y), (10., 0.));
}

#[test]
fn selected_3d_polyline_vertex_moves_in_xy_and_keeps_its_elevation() {
    let mut s = Session::new();
    let h = handle(&s.execute("3dpoly", &json!({"points":[[0,0,1],[4,2,7],[8,1,3]]})).unwrap());
    s.execute("vertexedit", &json!({"handle":h.hex(),"vertices":[{"handle":h.hex(),"index":1}],"delta":[3,-2]})).unwrap();
    let EntityKind::Polyline3d(p) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!() };
    assert_eq!(p.points.iter().map(|p| (p.x, p.y, p.z)).collect::<Vec<_>>(), [(0., 0., 1.), (7., 0., 7.), (8., 1., 3.)]);
}

#[test]
fn diagonal_vertex_window_selects_the_endpoint_with_ortho_on() {
    use cadcraft_engine::{Input, geom::Vec2, snap::tracking::CursorQuery};
    let mut s = Session::new();
    s.execute("setvar", &json!({"name":"ORTHOMODE","value":1})).unwrap();
    s.execute("setvar", &json!({"name":"OSMODE","value":0})).unwrap();
    let h = handle(&s.execute("line", &json!({"points":[[0,0],[10,0]]})).unwrap());
    s.set_selection(vec![h]);
    s.start("vertexedit").unwrap();
    s.input(Input::Point(Vec2::new(9., -1.))).unwrap();
    let p = s.current_prompt().unwrap();
    let query = CursorQuery { base: p.base, deferred: p.deferred, corner: p.corner, aperture: 1e-6, tol: 1e-6, now: 0., shift: false };
    let corner = s.snap_cursor(Vec2::new(11., 1.), &query).point;
    s.input(Input::Point(corner)).unwrap();
    assert_eq!(s.running.as_ref().unwrap().machine.vertex_markers(&s), [(Vec2::ZERO, false), (Vec2::new(10., 0.), true)]);
}

#[test]
fn tilted_lightweight_polyline_is_refused_before_any_vertex_moves() {
    use cadcraft_engine::geom::Vec3;
    let mut s = Session::new();
    let line = handle(&s.execute("line", &json!({"points":[[0,0],[10,0]]})).unwrap());
    let poly = handle(&s.execute("pline", &json!({"vertices":[[0,0],[2,3]]})).unwrap());
    s.doc_mut().unwrap().modify_entity(poly, |e| e.common.extrusion = Vec3::new(0., 0.6, 0.8)).unwrap();
    s.set_selection(vec![line, poly]);
    assert!(s.start("vertexedit").is_err());
    let err = s.execute("vertexedit", &json!({"first":[-1,-1],"second":[12,5],"delta":[3,4]})).unwrap_err();
    assert!(err.to_string().contains("tilted"));
    let EntityKind::Line(l) = &s.doc().unwrap().entity(line).unwrap().kind else { panic!() };
    assert_eq!((l.a.x, l.a.y, l.b.x, l.b.y), (0., 0., 10., 0.));
}

#[test]
fn planar_extrusion_noise_allows_vertex_edits() {
    let mut s = Session::new();
    let h = handle(&s.execute("pline", &json!({"vertices":[[0,0],[2,3]]})).unwrap());
    s.doc_mut().unwrap().modify_entity(h, |e| e.common.extrusion.x = 1e-13).unwrap();
    s.execute("vertexedit", &json!({"handles":[h.hex()],"first":[-1,-1],"second":[1,1],"delta":[3,4]})).unwrap();
}

#[test]
fn reversed_line_invalidates_pending_vertex_indices() {
    use cadcraft_engine::{Input, geom::Vec2};
    let mut s = Session::new();
    let h = handle(&s.execute("line", &json!({"points":[[0,0],[10,0]]})).unwrap());
    s.set_selection(vec![h]);
    s.start("vertexedit").unwrap();
    for p in [Vec2::new(-1., -1.), Vec2::new(1., 1.)] {
        s.input(Input::Point(p)).unwrap();
    }
    s.input(Input::Enter).unwrap();
    s.input(Input::Point(Vec2::ZERO)).unwrap();
    s.execute("reverse", &json!({"handles":[h.hex()]})).unwrap();
    s.input(Input::Point(Vec2::new(5., 0.))).unwrap();
    assert!(s.running.is_some(), "the invalid displacement should be refused");
    let EntityKind::Line(l) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!() };
    assert_eq!((l.a.x, l.b.x), (10., 0.));
}
