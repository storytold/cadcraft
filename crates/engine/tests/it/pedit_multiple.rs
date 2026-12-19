//! #2182: PEDIT Multiple at the command line, as AutoCAD: select several objects, turn lines and
//! arcs into polylines, then each option applies to all of them; Join joins them with each other.
//! #4325: splines in that selection are asked about too, then replaced by straight segments.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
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
