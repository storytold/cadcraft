//! #2182: PEDIT Multiple at the command line, as AutoCAD: select several objects, turn lines and
//! arcs into polylines, then each option applies to all of them; Join joins them with each other.
//! #4325: splines in that selection are asked about too, then replaced by straight segments.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2;
use serde_json::json;

fn polylines(s: &Session) -> Vec<(usize, bool, f64)> {
    s.doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| if let EntityKind::LwPolyline(p) = &e.kind { Some((p.vertices.len(), p.closed, p.const_width)) } else { None })
        .collect()
}

fn count(s: &Session) -> usize {
    s.doc().unwrap().model.len()
}

fn lines(s: &mut Session, pts: &[[f64; 4]]) {
    for p in pts {
        s.execute("line", &json!({ "points": [[p[0], p[1]], [p[2], p[3]]] })).unwrap();
    }
}

#[test]
fn join_turns_four_lines_into_one_closed_polyline() {
    let mut s = Session::new();
    lines(&mut s, &[[0.0, 0.0, 10.0, 0.0], [10.0, 0.0, 10.0, 5.0], [10.0, 5.0, 0.0, 5.0], [0.0, 5.0, 0.0, 0.0]]);
    for t in ["PEDIT", "M", "ALL", "", "Y", "J", "", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(polylines(&s), vec![(4, true, 0.0)]);
    assert_eq!(count(&s), 1);
    assert!(s.log.iter().any(|l| l.contains("3 segments added to polyline")), "{:?}", s.log);
}

#[test]
fn join_bridges_gaps_within_the_fuzz_distance_only() {
    // Two chains with a 0.5 gap between them.
    let gap = |s: &mut Session| lines(s, &[[0.0, 0.0, 10.0, 0.0], [10.5, 0.0, 20.0, 0.0]]);
    let mut s = Session::new();
    gap(&mut s);
    for t in ["PE", "M", "ALL", "", "Y", "J", "0", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(polylines(&s).len(), 2, "no fuzz: still two");
    let mut s = Session::new();
    gap(&mut s);
    for t in ["PE", "M", "ALL", "", "Y", "J", "1", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(polylines(&s).len(), 1, "a fuzz of 1 joins them");
}

#[test]
fn options_apply_to_all_and_undo_takes_one_back() {
    let mut s = Session::new();
    s.cmdline("pline 0,0 10,0 10,10").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("pline 20,0 30,0 30,10").unwrap();
    s.cmdline("").unwrap();
    for t in ["PEDIT", "M", "ALL", "", "W", "0.5", "C"] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(polylines(&s), vec![(3, true, 0.5), (3, true, 0.5)], "width and close on both");
    s.cmdline("U").unwrap();
    assert_eq!(polylines(&s), vec![(3, false, 0.5), (3, false, 0.5)], "Undo opens them again");
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
}

#[test]
fn lines_left_out_when_not_converted() {
    let mut s = Session::new();
    s.cmdline("pline 0,0 10,0 10,10").unwrap();
    s.cmdline("").unwrap();
    lines(&mut s, &[[20.0, 0.0, 30.0, 0.0]]);
    for t in ["PEDIT", "M", "ALL", "", "N", "C", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(polylines(&s), vec![(3, true, 0.0)], "only the polyline is edited");
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Line(_))), "the line stays a line");
}

#[test]
fn objects_selected_first_go_straight_to_multiple() {
    let mut s = Session::new();
    s.cmdline("pline 0,0 10,0 10,10").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("pline 20,0 30,0 30,10").unwrap();
    s.cmdline("").unwrap();
    let all: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    s.set_selection(all);
    for t in ["PEDIT", "W", "0.5", ""] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(polylines(&s), vec![(3, false, 0.5), (3, false, 0.5)], "no second selection asked for");
    assert!(s.running.is_none());
}

#[test]
fn decurve_after_fit_gives_back_the_vertices() {
    let mut s = Session::new();
    s.cmdline("pline 0,0 10,0 10,10 20,10").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("pline 0,20 10,20 10,30").unwrap();
    s.cmdline("").unwrap();
    for t in ["PEDIT", "M", "ALL", "", "S"] {
        s.cmdline(t).unwrap();
    }
    assert!(polylines(&s).iter().all(|p| p.0 > 4), "Spline adds vertices: {:?}", polylines(&s));
    s.cmdline("D").unwrap();
    assert_eq!(polylines(&s), vec![(4, false, 0.0), (3, false, 0.0)], "Decurve gives back each one's vertices");
    s.cmdline("").unwrap();
}

#[test]
fn decurve_still_gives_back_the_vertices_after_a_join_that_joins_nothing_or_is_undone() {
    let mut s = Session::new();
    s.cmdline("pline 0,0 10,0 10,10 20,10").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("pline 0,20 10,20 10,30").unwrap();
    s.cmdline("").unwrap();
    // Join with nothing in reach joins nothing: Decurve still gives back the vertices.
    for t in ["PEDIT", "M", "ALL", "", "S", "J", "0", "D"] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(polylines(&s), vec![(4, false, 0.0), (3, false, 0.0)], "after a Join that joined nothing");
    // Spline, a Join that joins them, Undo: Decurve gives back the vertices again.
    for t in ["S", "J", "100", "U", "D"] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(polylines(&s), vec![(4, false, 0.0), (3, false, 0.0)], "after an undone Join");
    s.cmdline("").unwrap();
}

fn widths(s: &Session) -> Vec<f64> {
    s.doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| if let EntityKind::LwPolyline(p) = &e.kind { Some(p) } else { None })
        .flat_map(|p| p.vertices.iter().flat_map(|v| [v.start_width, v.end_width]))
        .collect()
}

#[test]
fn convert_asks_again_for_an_answer_that_is_not_yes_or_no() {
    let mut s = Session::new();
    lines(&mut s, &[[0.0, 0.0, 10.0, 0.0]]);
    for t in ["PEDIT", "M", "ALL", ""] {
        s.cmdline(t).unwrap();
    }
    s.cmdline("foo").unwrap();
    assert!(s.prompt_text().contains("Convert"), "{}", s.prompt_text());
    assert_eq!(polylines(&s), vec![], "nothing converted on a wrong answer");
    s.cmdline("Y").unwrap();
    assert_eq!(polylines(&s).len(), 1);
    s.cmdline("").unwrap();

    // Single-polyline PEDIT asks again too.
    lines(&mut s, &[[0.0, 5.0, 10.0, 5.0]]);
    let l = s.doc().unwrap().model.last().unwrap().handle;
    s.set_selection(vec![l]);
    s.cmdline("PEDIT").unwrap();
    s.cmdline("foo").unwrap();
    assert!(s.prompt_text().contains("turn it into one"), "{}", s.prompt_text());
    s.cmdline("N").unwrap();
    assert!(s.running.is_none());
}

#[test]
fn decurve_after_width_keeps_the_new_width() {
    let mut s = Session::new();
    for t in ["PLINE", "0,0", "W", "0", "2", "10,0", "10,10", "20,10", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(widths(&s).iter().any(|w| *w > 0.0), "{:?}", widths(&s));
    for t in ["PEDIT", "M", "ALL", "", "S", "W", "0", "D", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(widths(&s).iter().all(|w| *w == 0.0), "Multiple: {:?}", widths(&s));

    let mut s = Session::new();
    for t in ["PLINE", "0,0", "W", "0", "2", "10,0", "10,10", "20,10", ""] {
        s.cmdline(t).unwrap();
    }
    let h = s.doc().unwrap().model.last().unwrap().handle;
    s.set_selection(vec![h]);
    for t in ["PEDIT", "S", "W", "0", "D", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(widths(&s).iter().all(|w| *w == 0.0), "single: {:?}", widths(&s));
}

fn spline_pts(control: &[[f64; 2]]) -> serde_json::Value {
    json!({ "control": control })
}

fn polys(s: &Session) -> Vec<cadcraft_engine::doc::LwPolyline> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::LwPolyline(p) = &e.kind { Some(p.clone()) } else { None }).collect()
}

/// The straight segments SPLINEDIT would make at `precision`, for the same control points.
fn segments_via_splinedit(control: &serde_json::Value, precision: u64) -> cadcraft_engine::doc::LwPolyline {
    let mut s = Session::new();
    let v = s.execute("spline", control).unwrap();
    let hex = v["handle"].as_str().unwrap();
    s.execute("splinedit", &json!({ "handle": hex, "option": "polyline", "precision": precision })).unwrap();
    let h = cadcraft_engine::doc::Handle::parse_hex(hex).unwrap();
    let EntityKind::LwPolyline(p) = s.doc().unwrap().entity(h).unwrap().kind.clone() else { panic!("not converted") };
    p
}

#[test]
fn multiple_converts_splines_into_straight_segments() {
    let control = spline_pts(&[[0.0, 0.0], [2.0, 3.0], [4.0, 0.0], [6.0, 3.0], [8.0, 0.0]]);
    let want = segments_via_splinedit(&control, 4);
    let mut s = Session::new();
    s.execute("spline", &control).unwrap();
    s.execute("spline", &spline_pts(&[[0.0, 10.0], [4.0, 14.0], [8.0, 10.0]])).unwrap();
    for t in ["PEDIT", "M", "ALL", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(s.prompt_text().contains("Splines"), "asks to convert splines: {}", s.prompt_text());
    s.cmdline("Y").unwrap();
    assert!(s.prompt_text().contains("precision"), "{}", s.prompt_text());
    let logged = s.log.len();
    s.cmdline("4.5").unwrap();
    assert!(s.log.iter().skip(logged).any(|l| l.contains("Requires an integer between 0 and 99.")));
    assert!(s.prompt_text().contains("precision"), "a bad precision is asked again");
    s.cmdline("4").unwrap();
    let got = polys(&s);
    assert_eq!(got.len(), 2, "both splines became polylines");
    assert!(got.iter().all(|p| p.vertices.iter().all(|v| v.bulge == 0.0)), "straight segments");
    assert_eq!(got[0].vertices.len(), want.vertices.len());
    assert!(got[0].vertices.iter().zip(&want.vertices).all(|(a, b)| a.p.near(b.p, 1e-9)));
    assert!(s.doc().unwrap().model.iter().all(|e| !matches!(e.kind, EntityKind::Spline(_))));
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
}

#[test]
fn declining_spline_conversion_leaves_them() {
    let mut s = Session::new();
    s.execute("spline", &spline_pts(&[[0.0, 0.0], [2.0, 2.0], [4.0, 0.0]])).unwrap();
    s.cmdline("pline 10,0 20,0 20,5").unwrap();
    s.cmdline("").unwrap();
    for t in ["PEDIT", "M", "ALL", "", "N", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(s.running.is_none());
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Spline(_))), "the spline stays");
    assert_eq!(polylines(&s), vec![(3, false, 0.0)], "the polyline is not edited after No");
}

#[test]
fn only_splines_are_not_reported_as_nothing_selected() {
    let mut s = Session::new();
    s.execute("spline", &spline_pts(&[[0.0, 0.0], [3.0, 1.0], [6.0, 0.0]])).unwrap();
    for t in ["PEDIT", "M", "ALL", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(s.running.is_some(), "a spline selection stays in PEDIT: {:?}", s.log);
    assert!(!s.log.iter().any(|l| l.contains("No polylines")), "{:?}", s.log);
    s.cmdline("N").unwrap();
    assert!(s.log.iter().any(|l| l.contains("No polylines to edit.")));
    assert!(s.running.is_none());
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Spline(_))));
}

#[test]
fn one_spline_asks_for_precision_then_joins_the_polyline_menu() {
    let control = spline_pts(&[[0.0, 0.0], [2.0, 3.0], [4.0, 0.0], [6.0, 3.0], [8.0, 0.0]]);
    let want = segments_via_splinedit(&control, 10);
    let mut s = Session::new();
    s.execute("spline", &control).unwrap();
    let h = s.doc().unwrap().model.last().unwrap().handle;
    s.set_selection(vec![h]);
    s.cmdline("PEDIT").unwrap();
    assert!(s.prompt_text().contains("turn it into one"), "{}", s.prompt_text());
    s.cmdline("Y").unwrap();
    assert!(s.prompt_text().contains("precision"), "{}", s.prompt_text());
    s.cmdline("").unwrap();
    let got = polys(&s);
    assert_eq!(got.len(), 1);
    assert!(got[0].vertices.iter().all(|v| v.bulge == 0.0));
    assert_eq!(got[0].vertices.len(), want.vertices.len());
    assert!(s.prompt_text().contains("Enter an option"), "{}", s.prompt_text());
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
}

#[test]
fn one_spline_on_a_locked_layer_is_not_converted() {
    let mut s = Session::new();
    s.execute("spline", &spline_pts(&[[0.0, 0.0], [2.0, 3.0], [4.0, 0.0]])).unwrap();
    let h = s.doc().unwrap().model.last().unwrap().handle;
    s.execute("properties.set", &json!({ "handles": [h.hex()], "layer": "L1" })).unwrap();
    s.execute("layer.set", &json!({ "name": "L1", "locked": true })).unwrap();
    s.set_selection(vec![h]);
    s.cmdline("PEDIT").unwrap();
    s.cmdline("Y").unwrap();
    assert!(s.prompt_text().contains("precision"), "{}", s.prompt_text());
    s.cmdline("").unwrap();
    assert!(s.log.iter().any(|l| l == "The object is on a locked layer."), "{:?}", s.log);
    assert!(matches!(s.doc().unwrap().entity(h).unwrap().kind, EntityKind::Spline(_)), "the spline stays");
    assert!(s.prompt_text().contains("precision"), "still asking, not the polyline menu: {}", s.prompt_text());
}

#[test]
fn undo_after_converting_one_spline_restores_it() {
    let mut s = Session::new();
    s.execute("spline", &spline_pts(&[[0.0, 0.0], [2.0, 3.0], [4.0, 0.0], [6.0, 3.0], [8.0, 0.0]])).unwrap();
    let h = s.doc().unwrap().model.last().unwrap().handle;
    s.set_selection(vec![h]);
    s.cmdline("PEDIT").unwrap();
    s.cmdline("Y").unwrap();
    s.cmdline("").unwrap();
    assert!(matches!(s.doc().unwrap().entity(h).unwrap().kind, EntityKind::LwPolyline(_)));
    s.cmdline("U").unwrap();
    assert!(matches!(s.doc().unwrap().entity(h).unwrap().kind, EntityKind::Spline(_)), "undo puts the spline back");
    assert!(s.prompt_text().contains("turn it into one"), "back at the convert question, not the polyline menu: {}", s.prompt_text());
}

#[test]
fn a_spline_removed_while_waiting_does_not_drop_the_rest() {
    let mut s = Session::new();
    let first = s.execute("spline", &spline_pts(&[[0.0, 0.0], [2.0, 3.0], [4.0, 0.0]])).unwrap();
    s.execute("spline", &spline_pts(&[[0.0, 10.0], [4.0, 14.0], [8.0, 10.0]])).unwrap();
    let gone = first["handle"].as_str().unwrap();
    for t in ["PEDIT", "M", "ALL", "", "Y"] {
        s.cmdline(t).unwrap();
    }
    assert!(s.prompt_text().contains("precision"), "{}", s.prompt_text());
    s.execute("erase", &json!({ "handles": [gone] })).unwrap();
    s.cmdline("4").unwrap();
    assert!(s.doc().unwrap().entity(cadcraft_engine::doc::Handle::parse_hex(gone).unwrap()).is_none());
    let got = polys(&s);
    assert_eq!(got.len(), 1, "the spline still queued is converted");
    assert!(got[0].vertices.iter().all(|v| v.bulge == 0.0));
    assert!(s.prompt_text().contains("Enter an option"), "{}", s.prompt_text());
    assert!(!s.log.iter().any(|l| l.contains("no such object")), "{:?}", s.log);
}

#[test]
fn a_spline_removed_before_yes_does_not_drop_the_rest() {
    let mut s = Session::new();
    let first = s.execute("spline", &spline_pts(&[[0.0, 0.0], [2.0, 3.0], [4.0, 0.0]])).unwrap();
    s.execute("spline", &spline_pts(&[[0.0, 10.0], [4.0, 14.0], [8.0, 10.0]])).unwrap();
    let gone = first["handle"].as_str().unwrap();
    for t in ["PEDIT", "M", "ALL", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(s.prompt_text().contains("Convert"), "{}", s.prompt_text());
    s.execute("erase", &json!({ "handles": [gone] })).unwrap();
    s.cmdline("Y").unwrap();
    assert!(s.prompt_text().contains("precision"), "the remaining spline is still converted: {}", s.prompt_text());
    assert!(!s.log.iter().any(|l| l.contains("no such object")), "{:?}", s.log);
    s.cmdline("4").unwrap();
    assert_eq!(polys(&s).len(), 1);
    assert!(s.prompt_text().contains("Enter an option"), "{}", s.prompt_text());
}

#[test]
fn a_spline_keeps_its_place_ahead_of_a_later_line() {
    let mut s = Session::new();
    let sp = s.execute("spline", &spline_pts(&[[0.0, 0.0], [2.0, 3.0], [4.0, 0.0]])).unwrap();
    let ln = s.execute("line", &json!({ "points": [[0.0, 10.0], [10.0, 10.0]] })).unwrap();
    let spline = cadcraft_engine::doc::Handle::parse_hex(sp["handle"].as_str().unwrap()).unwrap();
    let line = cadcraft_engine::doc::Handle::parse_hex(ln["handles"][0].as_str().unwrap()).unwrap();
    s.set_selection(vec![spline, line]);
    for t in ["PEDIT", "Y", "4"] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(s.selection(), vec![spline, line], "the spline stays first after it becomes a polyline");
    assert!(matches!(s.doc().unwrap().entity(spline).unwrap().kind, EntityKind::LwPolyline(_)));
    assert!(matches!(s.doc().unwrap().entity(line).unwrap().kind, EntityKind::LwPolyline(_)));
}

#[test]
fn a_layer_locked_while_waiting_is_left_unconverted() {
    let mut s = Session::new();
    let first = s.execute("spline", &spline_pts(&[[0.0, 0.0], [2.0, 3.0], [4.0, 0.0]])).unwrap();
    let second = s.execute("spline", &spline_pts(&[[0.0, 10.0], [4.0, 14.0], [8.0, 10.0]])).unwrap();
    let locked = cadcraft_engine::doc::Handle::parse_hex(first["handle"].as_str().unwrap()).unwrap();
    let open = cadcraft_engine::doc::Handle::parse_hex(second["handle"].as_str().unwrap()).unwrap();
    s.execute("properties.set", &json!({ "handles": [locked.hex()], "layer": "L1" })).unwrap();
    for t in ["PEDIT", "M", "ALL", "", "Y"] {
        s.cmdline(t).unwrap();
    }
    assert!(s.prompt_text().contains("precision"), "{}", s.prompt_text());
    s.execute("layer.set", &json!({ "name": "L1", "locked": true })).unwrap();
    s.cmdline("4").unwrap();
    assert!(matches!(s.doc().unwrap().entity(locked).unwrap().kind, EntityKind::Spline(_)), "the locked spline stays");
    assert!(matches!(s.doc().unwrap().entity(open).unwrap().kind, EntityKind::LwPolyline(_)));
    assert!(!s.selection().contains(&locked));
    assert!(s.prompt_text().contains("Enter an option"), "{}", s.prompt_text());
}

#[test]
fn skipping_every_spline_clears_the_selection() {
    let mut s = Session::new();
    let a = s.execute("spline", &spline_pts(&[[0.0, 0.0], [2.0, 3.0], [4.0, 0.0]])).unwrap();
    let b = s.execute("spline", &spline_pts(&[[0.0, 10.0], [4.0, 14.0], [8.0, 10.0]])).unwrap();
    let ha = a["handle"].as_str().unwrap();
    let hb = b["handle"].as_str().unwrap();
    s.execute("properties.set", &json!({ "handles": [ha, hb], "layer": "L1" })).unwrap();
    for t in ["PEDIT", "M", "ALL", "", "Y"] {
        s.cmdline(t).unwrap();
    }
    s.execute("layer.set", &json!({ "name": "L1", "locked": true })).unwrap();
    s.cmdline("4").unwrap();
    assert!(s.running.is_none());
    assert!(s.selection().is_empty(), "skipped splines are not left selected: {:?}", s.selection());
    assert!(s.log.iter().any(|l| l.contains("No polylines to edit.")));
    assert!(s.doc().unwrap().model.iter().all(|e| matches!(e.kind, EntityKind::Spline(_))));
}

#[test]
fn cancel_before_conversion_does_not_take_another_commands_undo() {
    let mut s = Session::new();
    s.execute("spline", &spline_pts(&[[0.0, 0.0], [2.0, 2.0], [4.0, 0.0]])).unwrap();
    for t in ["PEDIT", "M", "ALL", "", "Y"] {
        s.cmdline(t).unwrap();
    }
    assert!(s.prompt_text().contains("precision"), "{}", s.prompt_text());
    s.execute("line", &json!({ "points": [[0.0, 20.0], [10.0, 20.0]] })).unwrap();
    s.input(cadcraft_engine::Input::Cancel).unwrap();
    assert!(s.running.is_none());
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Line(_))), "cancel leaves the line");
    assert_eq!(s.undo().unwrap().as_deref(), Some("Line"));
    assert!(!s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Line(_))));
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Spline(_))));
}

#[test]
fn cancel_after_undoing_the_other_command_keeps_its_redo() {
    let mut s = Session::new();
    s.execute("spline", &spline_pts(&[[0.0, 0.0], [2.0, 2.0], [4.0, 0.0]])).unwrap();
    for t in ["PEDIT", "M", "ALL", "", "Y"] {
        s.cmdline(t).unwrap();
    }
    s.execute("line", &json!({ "points": [[0.0, 20.0], [10.0, 20.0]] })).unwrap();
    assert_eq!(s.undo().unwrap().as_deref(), Some("Line"));
    assert!(!s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Line(_))));
    s.input(cadcraft_engine::Input::Cancel).unwrap();
    assert!(s.running.is_none());
    assert!(s.doc().unwrap().model.iter().all(|e| matches!(e.kind, EntityKind::Spline(_))));
    assert_eq!(s.redo().unwrap().as_deref(), Some("Line"));
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Line(_))));
}

#[test]
fn a_later_edit_stays_its_own_undo_after_the_spline_is_converted() {
    let mut s = Session::new();
    s.execute("spline", &spline_pts(&[[0.0, 0.0], [2.0, 3.0], [4.0, 0.0]])).unwrap();
    let h = s.doc().unwrap().model.last().unwrap().handle;
    s.set_selection(vec![h]);
    s.cmdline("PEDIT").unwrap();
    s.cmdline("Y").unwrap();
    s.cmdline("").unwrap();
    s.execute("line", &json!({ "points": [[0.0, 20.0], [10.0, 20.0]] })).unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(s.undo().unwrap().as_deref(), Some("Line"));
    assert!(!s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Line(_))));
    assert!(matches!(s.doc().unwrap().entity(h).unwrap().kind, EntityKind::LwPolyline(_)), "the conversion stays");
    assert_eq!(s.undo().unwrap().as_deref(), Some("Polyline"));
    assert!(matches!(s.doc().unwrap().entity(h).unwrap().kind, EntityKind::Spline(_)));
}

#[test]
fn undo_does_not_restore_a_spline_on_a_layer_locked_after_conversion() {
    let mut s = Session::new();
    s.execute("spline", &spline_pts(&[[0.0, 0.0], [2.0, 3.0], [4.0, 0.0]])).unwrap();
    let h = s.doc().unwrap().model.last().unwrap().handle;
    s.execute("properties.set", &json!({ "handles": [h.hex()], "layer": "L1" })).unwrap();
    s.set_selection(vec![h]);
    s.cmdline("PEDIT").unwrap();
    s.cmdline("Y").unwrap();
    s.cmdline("").unwrap();
    assert!(matches!(s.doc().unwrap().entity(h).unwrap().kind, EntityKind::LwPolyline(_)));
    s.execute("layer.set", &json!({ "name": "L1", "locked": true })).unwrap();
    s.cmdline("U").unwrap();
    assert!(s.log.iter().any(|l| l == "The object is on a locked layer."), "{:?}", s.log);
    assert!(matches!(s.doc().unwrap().entity(h).unwrap().kind, EntityKind::LwPolyline(_)), "the polyline stays");
    assert!(s.prompt_text().contains("Enter an option"), "{}", s.prompt_text());
}

#[test]
fn undo_does_not_cover_a_later_edit_of_the_converted_polyline() {
    let mut s = Session::new();
    s.execute("spline", &spline_pts(&[[0.0, 0.0], [2.0, 3.0], [4.0, 0.0]])).unwrap();
    let h = s.doc().unwrap().model.last().unwrap().handle;
    s.set_selection(vec![h]);
    s.cmdline("PEDIT").unwrap();
    s.cmdline("Y").unwrap();
    s.cmdline("").unwrap();
    s.execute("pedit", &json!({ "handle": h.hex(), "option": "width", "width": 0.5 })).unwrap();
    s.cmdline("U").unwrap();
    assert!(s.log.iter().any(|l| l == "Nothing to undo."), "{:?}", s.log);
    let got = polylines(&s);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].2, 0.5, "the later width stays");
    assert!(matches!(s.doc().unwrap().entity(h).unwrap().kind, EntityKind::LwPolyline(_)));
}

fn only_polyline(s: &Session) -> (Vec<[f64; 2]>, bool) {
    let d = s.doc().unwrap();
    let ps: Vec<_> = d.model.iter().filter_map(|e| if let EntityKind::LwPolyline(p) = &e.kind { Some(p.clone()) } else { None }).collect();
    assert_eq!((ps.len(), d.model.len()), (1, 1), "one polyline and nothing else");
    (ps[0].vertices.iter().map(|v| [v.p.x, v.p.y]).collect(), ps[0].closed)
}

fn multiple_join(s: &mut Session, fuzz: &str) {
    for t in ["PE", "M", "ALL", "", "Y", "J", fuzz, ""] {
        s.cmdline(t).unwrap();
    }
}

/// Whether `p` lies on the infinite line through `a` and `b`.
fn on_line(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> bool {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    ((p[0] - a[0]) * dy - (p[1] - a[1]) * dx).abs() / dx.hypot(dy) < 1e-9
}

#[test]
fn join_with_a_fuzz_meets_two_lines_at_their_corner() {
    // #3784: the first line runs 0.2 past the second, which stops 0.3 short of the first; with a
    // fuzz of 0.5 the first is trimmed and the second extended to where they cross, as a fillet of
    // radius 0 would leave them, and each keeps its far end and its direction.
    let (l1, l2) = ([[0.0, 0.0], [10.2, 0.0]], [[10.0, 0.3], [10.0, 5.0]]);
    let mut s = Session::new();
    lines(&mut s, &[[l1[0][0], l1[0][1], l1[1][0], l1[1][1]], [l2[0][0], l2[0][1], l2[1][0], l2[1][1]]]);
    multiple_join(&mut s, "0.5");
    let (mut v, closed) = only_polyline(&s);
    assert!(!closed);
    if v.first() != Some(&l1[0]) {
        v.reverse();
    }
    assert_eq!(v.len(), 3, "{v:?}");
    assert_eq!((v[0], v[2]), (l1[0], l2[1]), "the far ends stay exactly where they were: {v:?}");
    assert!(on_line(v[1], l1[0], l1[1]) && on_line(v[1], l2[0], l2[1]), "the corner is on both lines: {v:?}");
}

#[test]
fn undo_in_the_command_takes_back_a_corner_move() {
    let before = [[0.0, 0.0, 10.2, 0.0], [10.0, 0.3, 10.0, 5.0]];
    let mut s = Session::new();
    lines(&mut s, &before);
    for t in ["PE", "M", "ALL", "", "Y", "J", "0.5"] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(polylines(&s), vec![(3, false, 0.0)], "joined at the corner");
    s.cmdline("U").unwrap();
    s.cmdline("").unwrap();
    let d = s.doc().unwrap();
    let ends: Vec<_> = d
        .model
        .iter()
        .filter_map(|e| {
            if let EntityKind::LwPolyline(p) = &e.kind { Some(p.vertices.iter().flat_map(|v| [v.p.x, v.p.y]).collect::<Vec<_>>()) } else { None }
        })
        .collect();
    assert_eq!(ends, before, "the two segments as they were before the join");
}

#[test]
fn join_with_a_fuzz_closes_three_lines_into_a_triangle_at_their_corners() {
    // #3784: three lines along the sides of the triangle P Q R, each end short of or past its
    // corner by 0.2 to 0.3, join with a fuzz of 0.5 into the closed triangle P Q R.
    let (p, q, r) = ([0.0, 0.0], [10.0, 0.0], [4.0, 8.0]);
    let along = |a: [f64; 2], b: [f64; 2], t: f64| {
        let l = (b[0] - a[0]).hypot(b[1] - a[1]);
        [a[0] + (b[0] - a[0]) * t / l, a[1] + (b[1] - a[1]) * t / l]
    };
    // P Q starts 0.2 short of P and runs 0.2 past Q; Q R starts and ends short; R P runs past both.
    let sides = [[along(p, q, 0.2), along(q, p, -0.2)], [along(q, r, 0.3), along(r, q, 0.2)], [along(r, p, -0.25), along(p, r, -0.2)]];
    let mut s = Session::new();
    lines(&mut s, &sides.map(|[a, b]| [a[0], a[1], b[0], b[1]]));
    multiple_join(&mut s, "0.5");
    let (v, closed) = only_polyline(&s);
    assert!(closed, "{v:?}");
    assert_eq!(v.len(), 3, "{v:?}");
    for c in [p, q, r] {
        assert!(v.iter().any(|x| (x[0] - c[0]).hypot(x[1] - c[1]) < 1e-9), "a vertex at the corner {c:?}: {v:?}");
    }
}

#[test]
fn join_with_a_fuzz_leaves_lines_further_apart_and_meeting_lines_as_they_are() {
    // The same corner as above, 0.36 apart, stays two polylines with a fuzz of 0.3.
    let mut s = Session::new();
    lines(&mut s, &[[0.0, 0.0, 10.2, 0.0], [10.0, 0.3, 10.0, 5.0]]);
    multiple_join(&mut s, "0.3");
    assert_eq!(polylines(&s).len(), 2, "the gap is wider than the fuzz");
    // Lines whose ends meet keep their points exactly, with no fuzz and with one.
    for fuzz in ["0", "0.5"] {
        let mut s = Session::new();
        lines(&mut s, &[[0.0, 0.0, 10.0, 0.0], [10.0, 0.0, 13.0, 4.0]]);
        multiple_join(&mut s, fuzz);
        let (mut v, _) = only_polyline(&s);
        if v.first() != Some(&[0.0, 0.0]) {
            v.reverse();
        }
        assert_eq!(v, vec![[0.0, 0.0], [10.0, 0.0], [13.0, 4.0]], "fuzz {fuzz}");
    }
}

/// Two lines towards a corner at the origin: the first along +X from 10 stopping `s1` short of
/// it, the second out from it at `deg` degrees starting `s2` short of it and running 10.
fn corner(deg: f64, s1: f64, s2: f64) -> ([[f64; 2]; 2], [[f64; 2]; 2]) {
    let (c, s) = (deg.to_radians().cos(), deg.to_radians().sin());
    ([[10.0, 0.0], [s1, 0.0]], [[s2 * c, s2 * s], [10.0 * c, 10.0 * s]])
}

/// The polyline's points from the first line's far end.
fn from(s: &Session, start: [f64; 2]) -> Vec<[f64; 2]> {
    let (mut v, _) = only_polyline(s);
    if v.first() != Some(&start) {
        v.reverse();
    }
    v
}

#[test]
fn join_with_a_fuzz_meets_lines_at_corners_from_6_to_170_degrees() {
    // #3784: both lines stop short of the corner, their ends within the fuzz of 0.5 of each other
    // (0.35 to 0.46 apart), though at a sharp corner the crossing is further than the fuzz from
    // them. Each line is extended to the corner and keeps its far end. Every angle is checked
    // before the test fails, so a failure lists all the angles that went wrong.
    let mut wrong = Vec::new();
    for (deg, s1, s2) in [
        (6.0, 4.3, 4.3),
        (10.0, 2.58, 2.58),
        (20.0, 1.0, 1.0),
        (30.0, 0.8, 0.8),
        (45.0, 0.6, 0.6),
        (60.0, 0.52, 0.26),
        (90.0, 0.3, 0.3),
        (135.0, 0.24, 0.24),
        (170.0, 0.22, 0.22),
    ] {
        let (l1, l2) = corner(deg, s1, s2);
        let gap = (l1[1][0] - l2[0][0]).hypot(l1[1][1] - l2[0][1]);
        assert!(gap < 0.5, "{deg}: the ends are {gap} apart");
        let mut s = Session::new();
        lines(&mut s, &[[l1[0][0], l1[0][1], l1[1][0], l1[1][1]], [l2[0][0], l2[0][1], l2[1][0], l2[1][1]]]);
        multiple_join(&mut s, "0.5");
        let v = from(&s, l1[0]);
        let ok = v.len() == 3 && (v[0], v[2]) == (l1[0], l2[1]) && v[1][0].hypot(v[1][1]) < 1e-9;
        if !ok {
            wrong.push((deg, v));
        }
    }
    assert!(wrong.is_empty(), "far ends kept and the corner at the origin, not: {wrong:?}");
}

#[test]
fn json_join_with_a_fuzz_meets_lines_at_their_corner() {
    // The JSON form's single-polyline Join with a fuzz takes the same corner (30 degrees, ends
    // 0.41 apart, fuzz 0.5).
    let (l1, l2) = corner(30.0, 0.8, 0.8);
    let mut s = Session::new();
    let h = |v: serde_json::Value| v["handle"].as_str().or_else(|| v["handles"][0].as_str()).unwrap().to_string();
    let a = h(s.execute("line", &json!({ "points": [l1[0], l1[1]] })).unwrap());
    let b = h(s.execute("line", &json!({ "points": [l2[0], l2[1]] })).unwrap());
    let r = s.execute("pedit", &json!({ "handle": a, "option": "join", "join": [b], "fuzz": 0.5 })).unwrap();
    assert_eq!(r["joined"], json!(1), "{r}");
    let v = from(&s, l1[0]);
    assert_eq!((v.len(), v[0], v[2]), (3, l1[0], l2[1]), "{v:?}");
    assert!(v[1][0].hypot(v[1][1]) < 1e-9, "the corner is at the origin: {v:?}");
}

#[test]
fn join_with_a_fuzz_does_not_run_nearly_parallel_lines_out_to_a_far_crossing() {
    // Lines 1 degree apart, ends 0.25 apart: their crossing is over 8 back along both, more than
    // ten times the fuzz of 0.5, so they join without either end moving further than the fuzz.
    let (c, s1) = (1f64.to_radians().cos(), 1f64.to_radians().sin());
    let (l1, l2) = ([[-20.0, 0.0], [10.0, 0.0]], [[10.2, 0.15], [10.2 + 20.0 * c, 0.15 + 20.0 * s1]]);
    let mut s = Session::new();
    lines(&mut s, &[[l1[0][0], l1[0][1], l1[1][0], l1[1][1]], [l2[0][0], l2[0][1], l2[1][0], l2[1][1]]]);
    multiple_join(&mut s, "0.5");
    let v = from(&s, l1[0]);
    assert_eq!((v.len(), v[0], v[2]), (3, l1[0], l2[1]), "{v:?}");
    let near = |p: [f64; 2]| (v[1][0] - p[0]).hypot(v[1][1] - p[1]) <= 0.5;
    assert!(near(l1[1]) && near(l2[0]), "the joint stays by the ends: {v:?}");
}

#[test]
fn join_with_a_fuzz_below_one_millionth_moves_no_end_more_than_ten_fuzz_distances() {
    // A fuzz of 1e-9, under the 1e-6 the ends are matched within: lines 0.0057 degrees apart, ends
    // 5e-10 apart, cross 5e-6 back from both ends, 5000 fuzz distances. No end moves further than
    // ten fuzz distances, so the joint stays by the ends instead of going to that crossing.
    let fuzz = 1e-9;
    let (l1, l2) = ([[-10.0, 0.0], [0.0, 0.0]], [[0.0, 5e-10], [10.0, 0.0010000005]]);
    let mut s = Session::new();
    lines(&mut s, &[[l1[0][0], l1[0][1], l1[1][0], l1[1][1]], [l2[0][0], l2[0][1], l2[1][0], l2[1][1]]]);
    multiple_join(&mut s, "0.000000001");
    let v = from(&s, l1[0]);
    assert_eq!((v.len(), v[0], v[2]), (3, l1[0], l2[1]), "{v:?}");
    let moved = |p: [f64; 2]| (v[1][0] - p[0]).hypot(v[1][1] - p[1]) / fuzz;
    let (m1, m2) = (moved(l1[1]), moved(l2[0]));
    assert!(m1 <= 10.0 && m2 <= 10.0, "the ends moved {m1} and {m2} fuzz distances: {v:?}");
}

#[test]
fn join_with_a_fuzz_gives_a_short_middle_line_the_same_corners_in_either_selection_order() {
    // #4151 review: a line 0.4 long between two lines whose near ends are within the fuzz of 0.5
    // of it, each crossing its line 0.1 in from one of its ends. Where the two corners leave it
    // running the same way it is trimmed at both. Where they would pass each other (each
    // neighbour crossing it nearer the other neighbour's end), meeting both would turn it round, so
    // it keeps its own ends and its neighbours run to them. Either way the polyline is the same
    // whichever line is selected first and whichever way the outer lines were drawn, and the
    // middle line keeps its direction. Every combination is checked before the test fails.
    let (a, b) = ([0.0, 0.0], [0.4, 0.0]);
    // From each outer line's near end to the middle line's: 0.38 along the outer line.
    let e = [0.35, -0.15];
    let at = |p: [f64; 2], k: f64| [p[0] + k * e[0], p[1] + k * e[1]];
    let near = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-9;
    let mut wrong = Vec::new();
    for (t, crossed) in [(-0.1, false), (0.1, true)] {
        // The first outer line crosses the middle one's line at x1, the second at x2.
        let (x1, x2) = ([0.2 + t, 0.0], [0.2 - t, 0.0]);
        let (n1, n3) = (at(x1, -1.0), at(x2, 1.0));
        let (f1, f3) = (at(n1, -20.0), at(n3, 20.0));
        let mut first: Option<Vec<[f64; 2]>> = None;
        for (flip1, flip3, reverse) in (0..8).map(|k| (k & 1 == 1, k & 2 == 2, k & 4 == 4)) {
            let l1 = if flip1 { [n1, f1] } else { [f1, n1] };
            let l3 = if flip3 { [f3, n3] } else { [n3, f3] };
            let mut order = [l1, [a, b], l3];
            if reverse {
                order.reverse();
            }
            let mut s = Session::new();
            lines(&mut s, &order.map(|[p, q]| [p[0], p[1], q[0], q[1]]));
            multiple_join(&mut s, "0.5");
            let d = s.doc().unwrap();
            let mut v: Vec<[f64; 2]> = match d.model.iter().map(|e| &e.kind).collect::<Vec<_>>().as_slice() {
                [EntityKind::LwPolyline(p)] => p.vertices.iter().map(|v| [v.p.x, v.p.y]).collect(),
                _ => Vec::new(),
            };
            if v.first() != Some(&f1) {
                v.reverse();
            }
            let case = (crossed, flip1, flip3, reverse);
            // The far ends stay, and the middle segment runs from the first neighbour's side to the
            // other's, as the middle line does.
            let ok = v.len() == 4 && (v[0], v[3]) == (f1, f3) && (v[2][0] - v[1][0]) * (b[0] - a[0]) + (v[2][1] - v[1][1]) * (b[1] - a[1]) > 0.0;
            if !ok {
                wrong.push((case, "far ends or direction", v));
                continue;
            }
            let rule = if crossed { near(v[1], a) && near(v[2], b) } else { near(v[1], x1) && near(v[2], x2) };
            if !rule {
                wrong.push((case, "corners", v.clone()));
            }
            match &first {
                None => first = Some(v),
                Some(f) if !f.iter().zip(&v).all(|(p, q)| near(*p, *q)) => wrong.push((case, "differs from the first order", v)),
                Some(_) => {}
            }
        }
    }
    assert!(wrong.is_empty(), "(crossed, first drawn reversed, last drawn reversed, selection reversed): {wrong:?}");
}

#[test]
fn join_without_a_fuzz_takes_a_line_shorter_than_a_millionth_as_drawn() {
    // #4151 review: ends meet within 1e-6 even with no fuzz. A line 8e-7 long, both ends within
    // 1e-6 of the first line's end, goes on as drawn, so the chain ends 1e-7 past the first line,
    // 9e-7 from the third line's start, and the third joins too: one polyline of 4 points. Taken
    // by its nearer end, the chain would end 1.7e-6 from the third line, which would stay apart.
    // The same with a fuzz below 1e-6, which neither end of the short line is within.
    for fuzz in ["0", "0.000000001"] {
        let mut s = Session::new();
        lines(&mut s, &[[0.0, 0.0, 10.0, 0.0], [10.0000009, 0.0, 10.0000001, 0.0], [9.9999992, 0.0, 20.0, 0.0]]);
        multiple_join(&mut s, fuzz);
        assert_eq!(polylines(&s), vec![(4, false, 0.0)], "fuzz {fuzz}");
    }
    // The JSON form's Join, with no fuzz given, takes both onto the first line the same way.
    let mut s = Session::new();
    let h = |v: serde_json::Value| v["handle"].as_str().or_else(|| v["handles"][0].as_str()).unwrap().to_string();
    let [a, b, c] = [[[0.0, 0.0], [10.0, 0.0]], [[10.0000009, 0.0], [10.0000001, 0.0]], [[9.9999992, 0.0], [20.0, 0.0]]]
        .map(|p| h(s.execute("line", &json!({ "points": p })).unwrap()));
    let r = s.execute("pedit", &json!({ "handle": a, "option": "join", "join": [b, c] })).unwrap();
    assert_eq!(r["joined"], json!(2), "{r}");
}

#[test]
fn join_with_a_fuzz_does_not_run_a_line_back_to_a_neighbour_that_overlaps_it() {
    // #4151 review: a line 0.4 along the X axis from the origin; before it a line at 45 degrees
    // ending 0.22 from its start, which crosses the axis at x = 0.3; after it a line on along the
    // axis starting inside it, a gap with no corner. With a fuzz of 0.5, meeting the corner at 0.3
    // when the next line starts at 0.25 would leave the polyline running back from 0.3 to 0.25, so
    // the middle line keeps its ends and the sloped line runs to its start. When the next line
    // starts at 0.35 the corner leaves it running on and is met. In every selection order and
    // drawing direction no span runs back along the axis. (From 0.2 the middle line's ends are
    // equally near the next line's start, so in some orders it is joined as drawn, backwards: a
    // separate matter.) Every case is checked before the test fails.
    let (f1, n1, a, b) = ([-5.0, -5.3], [0.1, -0.2], [0.0, 0.0], [0.4, 0.0]);
    let near = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-9;
    let mut wrong = Vec::new();
    for (start, corner) in [(0.25, a), (0.35, [0.3, 0.0])] {
        let f3 = [5.0, 0.0];
        for k in 0..16 {
            let flip = |bit: u32, l: [[f64; 2]; 2]| if k & (1 << bit) != 0 { [l[1], l[0]] } else { l };
            let mut order = [flip(0, [f1, n1]), flip(1, [a, b]), flip(2, [[start, 0.0], f3])];
            if k & 8 != 0 {
                order.reverse();
            }
            let mut s = Session::new();
            lines(&mut s, &order.map(|[p, q]| [p[0], p[1], q[0], q[1]]));
            multiple_join(&mut s, "0.5");
            let d = s.doc().unwrap();
            let mut v: Vec<[f64; 2]> = match d.model.iter().map(|e| &e.kind).collect::<Vec<_>>().as_slice() {
                [EntityKind::LwPolyline(p)] => p.vertices.iter().map(|v| [v.p.x, v.p.y]).collect(),
                _ => Vec::new(),
            };
            if v.first() != Some(&f1) {
                v.reverse();
            }
            let ok = v.len() == 4 && (v[0], v[3]) == (f1, f3) && near(v[1], corner) && v[2][1].abs() < 1e-9 && v[1][0] < v[2][0] && v[2][0] < v[3][0];
            if !ok {
                wrong.push((start, k, v));
            }
        }
    }
    assert!(wrong.is_empty(), "(next line's start, case bits: first, middle, last drawn reversed, selection reversed): {wrong:?}");
}

/// The polyline's points after a Multiple Join of `ends` (each line from one point to the other)
/// with `fuzz`, read from the end at `first`; empty unless they all became one polyline.
fn joined_from(ends: &[[[f64; 2]; 2]], fuzz: &str, first: [f64; 2]) -> Vec<[f64; 2]> {
    let mut s = Session::new();
    lines(&mut s, &ends.iter().map(|[p, q]| [p[0], p[1], q[0], q[1]]).collect::<Vec<_>>());
    multiple_join(&mut s, fuzz);
    let d = s.doc().unwrap();
    let mut v: Vec<[f64; 2]> = match d.model.iter().map(|e| &e.kind).collect::<Vec<_>>().as_slice() {
        [EntityKind::LwPolyline(p)] => p.vertices.iter().map(|v| [v.p.x, v.p.y]).collect(),
        _ => Vec::new(),
    };
    if v.first() != Some(&first) {
        v.reverse();
    }
    v
}

#[test]
fn join_with_a_fuzz_runs_a_line_its_own_way_from_a_neighbour_that_keeps_its_ends() {
    // #4151 review, fuzz 5. A runs up the line y = x + 2 to (-1,1); B runs along y = 3 from
    // (-1,3) to (4,3); C from (2,2) to (5,0), on y = 2 - 2(x - 2)/3; D from (4,4) on to (50,40).
    // A and B cross at (1,3), B and C at (0.5,3): B's corners pass each other, so B keeps its
    // ends and A runs to (-1,3). C and D cross at (1.7,2.2), behind C's start, so they have no
    // corner and the polyline runs on from C's start to D's (4,4). Starting C at B's end (4,3)
    // would run it from there to (4,4), back across its own direction (3,-2), so C keeps its
    // start (2,2) too and a segment joins B's end to it. The polyline is A's start, B's two ends,
    // C's start, D's two ends.
    let lines = [[[-50.0, -48.0], [-1.0, 1.0]], [[-1.0, 3.0], [4.0, 3.0]], [[2.0, 2.0], [5.0, 0.0]], [[4.0, 4.0], [50.0, 40.0]]];
    let want = vec![[-50.0, -48.0], [-1.0, 3.0], [4.0, 3.0], [2.0, 2.0], [4.0, 4.0], [50.0, 40.0]];
    assert_eq!(joined_from(&lines, "5", [-50.0, -48.0]), want);
}

#[test]
fn join_with_a_fuzz_keeps_both_ends_of_two_lines_in_a_row_that_keep_them() {
    // #4151 review, fuzz 5. A runs down from (-39,11) to (0,1), on y = 1 - 10x/39, which meets
    // B, (0,0) to (4,0), at (3.9,0). C, (2.2,1) to (7,-2), meets B's line at (3.8,0): B's corners
    // pass each other and B keeps its ends. C and D, (7,0) to (47,-4), cross at about
    // (3.19,0.38), nearer C's start than its corner with B: C's corners pass each other too, so
    // C keeps its ends as well. A runs to B's start, D
    // from C's end, and a segment joins B's end (4,0) to C's start (2.2,1), so neither is lost,
    // whichever way the lines are drawn and selected (the lines the other way round: the reverse
    // order, each drawn from its other end).
    let lines = [[[-39.0, 11.0], [0.0, 1.0]], [[0.0, 0.0], [4.0, 0.0]], [[2.2, 1.0], [7.0, -2.0]], [[7.0, 0.0], [47.0, -4.0]]];
    let want = vec![[-39.0, 11.0], [0.0, 0.0], [4.0, 0.0], [2.2, 1.0], [7.0, -2.0], [47.0, -4.0]];
    let turned: Vec<[[f64; 2]; 2]> = lines.iter().rev().map(|[p, q]| [*q, *p]).collect();
    assert_eq!(joined_from(&lines, "5", [-39.0, 11.0]), want, "as drawn");
    assert_eq!(joined_from(&turned, "5", [-39.0, 11.0]), want, "the other way round");
}

#[test]
fn join_keeps_a_spline_that_was_picked_before_the_line() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "A" })).unwrap();
    s.execute("layer.new", &json!({ "name": "B" })).unwrap();
    let sp = s.execute("spline", &spline_pts(&[[0.0, 0.0], [5.0, 0.0], [10.0, 0.0]])).unwrap();
    let spline = cadcraft_engine::doc::Handle::parse_hex(sp["handle"].as_str().unwrap()).unwrap();
    s.execute("properties.set", &json!({ "handles": [spline.hex()], "layer": "A" })).unwrap();
    let ln = s.execute("line", &json!({ "points": [[10.0, 0.0], [20.0, 0.0]] })).unwrap();
    let line = cadcraft_engine::doc::Handle::parse_hex(ln["handles"][0].as_str().unwrap()).unwrap();
    s.execute("properties.set", &json!({ "handles": [line.hex()], "layer": "B" })).unwrap();
    s.set_selection(vec![spline, line]);
    for t in ["PEDIT", "Y", "8", "J", "0", ""] {
        s.cmdline(t).unwrap();
    }
    let d = s.doc().unwrap();
    let polys: Vec<_> = d.model.iter().filter(|e| matches!(e.kind, EntityKind::LwPolyline(_))).collect();
    assert_eq!(polys.len(), 1, "the line joined the converted spline");
    assert_eq!(polys[0].handle, spline, "the spline's handle is the one that remains");
    assert_eq!(polys[0].common.layer, "A");
    assert!(d.entity(line).is_none(), "the line was joined away");
}

/// PEDIT Multiple Join with `fuzz` and the join type `kind` over everything `script` draws: the
/// polyline's vertices with their bulges, from `start` on, and whether it is closed.
fn joined_as(script: &str, kind: &str, fuzz: &str, start: Vec2) -> (Vec<(Vec2, f64)>, bool) {
    let mut s = Session::new();
    s.script(script).unwrap();
    for t in ["PE", "M", "ALL", "", "Y", "J", "J", kind, fuzz, ""] {
        s.cmdline(t).unwrap();
    }
    assert!(s.running.is_none(), "{kind} on {script}: {}", s.prompt_text());
    let all: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.kind.clone()).collect();
    let [EntityKind::LwPolyline(p)] = all.as_slice() else { panic!("{kind}: not one polyline: {all:?}") };
    let mut v: Vec<(Vec2, f64)> = p.vertices.iter().map(|v| (v.p, v.bulge)).collect();
    if !p.closed && !v[0].0.near(start, 1e-9) {
        // Run it the other way: each bulge belongs to the segment after its vertex.
        let bulges: Vec<f64> = v.iter().rev().skip(1).map(|x| -x.1).chain([0.0]).collect();
        v = v.iter().rev().zip(bulges).map(|(x, b)| (x.0, b)).collect();
    }
    (v, p.closed)
}

#[test]
fn join_type_add_puts_a_segment_across_the_gap() {
    let at = |v: &[(Vec2, f64)]| v.iter().map(|x| (x.0.x, x.0.y)).collect::<Vec<_>>();
    let near = |v: &[(Vec2, f64)], want: &[(f64, f64)]| v.len() == want.len() && v.iter().zip(want).all(|(a, b)| a.0.near(Vec2::new(b.0, b.1), 1e-9));

    // #4205: parallel lines side by side. Neither turns towards the other.
    let parallel = "LINE 0,0 10,0\n\nLINE 10,0.3 20,0.3\n\n";
    let across = [(0.0, 0.0), (10.0, 0.0), (10.0, 0.3), (20.0, 0.3)];
    for kind in ["Add", "Both", "a", "b"] {
        let (v, _) = joined_as(parallel, kind, "0.5", Vec2::ZERO);
        assert!(near(&v, &across), "{kind}: {:?}", at(&v));
    }
    // Enter keeps the type shown, Extend: no segment is added.
    assert_eq!(joined_as(parallel, "", "0.5", Vec2::ZERO).0.len(), 3);

    // Two lines with a corner: Both meets there, Add leaves them as drawn.
    let corner = "LINE 0,0 10.2,0\n\nLINE 10,0.3 10,5\n\n";
    let (both, _) = joined_as(corner, "Both", "0.5", Vec2::ZERO);
    assert!(near(&both, &[(0.0, 0.0), (10.0, 0.0), (10.0, 5.0)]), "{:?}", at(&both));
    let (add, _) = joined_as(corner, "Add", "0.5", Vec2::ZERO);
    assert!(near(&add, &[(0.0, 0.0), (10.2, 0.0), (10.0, 0.3), (10.0, 5.0)]), "{:?}", at(&add));

    // A line with a corner on one side and none on the other: the corner is met, and no line turns.
    let (v, _) = joined_as("LINE 0,0 10.2,0\n\nLINE 10,0.3 10.5,0.3\n\nLINE 10.1,0.5 10.1,5\n\n", "Both", "0.45", Vec2::ZERO);
    assert!(near(&v, &[(0.0, 0.0), (10.2, 0.0), (10.0, 0.3), (10.1, 0.3), (10.1, 5.0)]), "{:?}", at(&v));
    // Two lines along one line that overlap: Both trims one, no segment runs back.
    let (v, _) = joined_as("LINE 0,0 10.3,0\n\nLINE 10,0 20,0\n\n", "Both", "0.5", Vec2::ZERO);
    assert!(near(&v, &[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)]), "{:?}", at(&v));
    // The second starts behind the first: it is the one trimmed.
    let (v, _) = joined_as("LINE 0,0 0.2,0\n\nLINE -0.1,0 10,0\n\n", "Both", "0.5", Vec2::ZERO);
    assert!(near(&v, &[(0.0, 0.0), (0.2, 0.0), (10.0, 0.0)]), "{:?}", at(&v));

    // Run from right to left, the overlap ends at the same place.
    let (v, _) = joined_as("LINE 20,0 10,0\n\nLINE 0,0 10.3,0\n\n", "Both", "0.5", Vec2::ZERO);
    assert!(near(&v, &[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)]), "{:?}", at(&v));
    // So do those of three lines in a row.
    for script in ["LINE 0,0 1,0\n\nLINE 0.7,0 1.4,0\n\nLINE 1.2,0 2.4,0\n\n", "LINE 2.4,0 1.2,0\n\nLINE 0.7,0 1.4,0\n\nLINE 0,0 1,0\n\n"] {
        let (v, _) = joined_as(script, "Both", "0.5", Vec2::ZERO);
        assert!(near(&v, &[(0.0, 0.0), (0.7, 0.0), (1.2, 0.0), (2.4, 0.0)]), "{script}: {:?}", at(&v));
    }
    // An overlap stays trimmed when the line has no room left for its other corner, at (0.2, 0).
    let (v, _) = joined_as("LINE 0,0 0.3,0\n\nLINE -0.1,0 1,0\n\nLINE 0.6,0.1 5,1.2\n\n", "Both", "0.5", Vec2::ZERO);
    assert!(near(&v, &[(0.0, 0.0), (0.3, 0.0), (1.0, 0.0), (0.6, 0.1), (5.0, 1.2)]), "{:?}", at(&v));

    // #4204: an arc (a half circle of radius 5) beside a gap stays on its own circle.
    for kind in ["Add", "Both"] {
        let (v, _) = joined_as("LINE 0,0 10,0\n\nARC C 10.3,5 10.3,0 10.3,10\n", kind, "0.5", Vec2::ZERO);
        assert!(near(&v, &[(0.0, 0.0), (10.0, 0.0), (10.3, 0.0), (10.3, 10.0)]), "{kind}: {:?}", at(&v));
        assert!((v[2].1 - 1.0).abs() < 1e-9 && v[1].1 == 0.0, "{kind}: {v:?}");
    }

    // The gap that closes the polyline gets its segment too.
    let (v, closed) = joined_as("LINE 0,0 10,0\n\nLINE 10,0 10,5\n\nLINE 10,5 0,0.4\n\n", "Add", "0.5", Vec2::ZERO);
    assert!(closed && v.len() == 4, "{:?}", at(&v));
    // Lines all along one line, near enough to close: every overlap is trimmed, and only the closing
    // segment runs back.
    let (v, closed) = joined_as("LINE 0,0 0.6,0\n\nLINE 0.5,0 0.9,0\n\n", "Both", "1", Vec2::ZERO);
    assert!(closed && near(&v, &[(0.0, 0.0), (0.5, 0.0), (0.9, 0.0)]), "{:?}", at(&v));
    let (v, closed) = joined_as("LINE 0,0 10,0\n\nLINE 7,0 14,0\n\nLINE 12,0 24,0\n\n", "Both", "25", Vec2::ZERO);
    assert!(closed && near(&v, &[(0.0, 0.0), (7.0, 0.0), (12.0, 0.0), (24.0, 0.0)]), "{:?}", at(&v));
}

#[test]
fn json_join_takes_the_join_type() {
    let mut s = Session::new();
    lines(&mut s, &[[0.0, 0.0, 10.0, 0.0], [10.0, 0.3, 20.0, 0.3]]);
    let h: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    let join =
        |s: &mut Session, kind: &str| s.execute("pedit", &json!({ "handle": h[0], "option": "join", "join": [h[1]], "fuzz": 0.5, "joinType": kind }));
    assert!(join(&mut s, "weld").is_err());
    assert_eq!(s.doc().unwrap().model.len(), 2, "a refused join type changes nothing");
    join(&mut s, "both").unwrap();
    assert_eq!(only_polyline(&s).0.len(), 4);
}

/// A segment goes only where two objects are joined, not at a vertex of a polyline after an arc so
/// flat that its end is rounded: the polyline's own vertices come out as they do from a Join to a
/// line that starts right at its end.
#[test]
fn join_type_add_leaves_the_vertices_of_a_polyline() {
    let joined_to = |start: [f64; 2], fuzz: f64| {
        let mut s = Session::new();
        let r = s.execute("pline", &json!({ "vertices": [{ "p": [0, 0], "bulge": 1e-9 }, [200, 110], [200, 130]] })).unwrap();
        lines(&mut s, &[[start[0], start[1], 230.0, 135.0]]);
        let other = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
        s.execute("pedit", &json!({ "handle": r["handle"], "option": "join", "join": [other], "fuzz": fuzz, "joinType": "add" })).unwrap();
        polys(&s)[0].vertices.iter().map(|v| (v.p, v.bulge)).collect::<Vec<_>>()
    };
    let mut want = joined_to([200.0, 130.0], 0.0);
    assert_eq!(want.len(), 4);
    want.insert(3, (Vec2::new(200.0, 130.3), 0.0));
    assert_eq!(joined_to([200.0, 130.3], 0.5), want);
}
