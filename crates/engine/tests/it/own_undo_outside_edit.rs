//! A command's own Undo option puts back an earlier drawing. An edit made through another path
//! while the command waits is in no snapshot taken before it, so Undo refuses to go past it.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, EntityKind, Handle};
use cadcraft_engine::geom::PolyVertex;
use serde_json::json;

fn session(lines: &[&str]) -> Session {
    let mut s = Session::new();
    for l in lines {
        s.cmdline(&format!("LINE {l}")).unwrap();
        s.cmdline("").unwrap();
    }
    s
}

/// A horizontal line through a vertical one, and a second horizontal line 10 above.
fn corners() -> Session {
    session(&["0,0 12,0", "10,-2 10,12", "0,10 12,10"])
}

/// An edit that does not come from the running command.
fn outside(s: &mut Session) -> Handle {
    let r = s.execute("line", &json!({ "points": [[0, 100], [5, 100]] })).unwrap();
    Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap()
}

fn drawing(s: &Session) -> Drawing {
    s.doc().unwrap().clone()
}

fn typed(s: &mut Session, inputs: &[&str]) {
    for t in inputs {
        s.cmdline(t).unwrap();
    }
}

/// Undo after an outside edit: nothing changes, the command keeps running and says why.
fn assert_refused(s: &mut Session, line: Handle) {
    let before = drawing(s);
    let refusals = |s: &Session| s.log.iter().filter(|l| l.starts_with("Cannot undo")).count();
    let said = refusals(s);
    s.cmdline("U").unwrap();
    assert!(s.doc().unwrap().entity(line).is_some(), "the outside edit stays");
    assert!(drawing(s) == before, "a refused Undo changes nothing");
    assert!(s.running.is_some(), "the command keeps running");
    assert!(refusals(s) > said, "{:?}", s.log);
}

/// A step made after a refusal can still be undone.
fn undoes_a_later_step(s: &mut Session, step: &[&str]) {
    let before = drawing(s);
    typed(s, step);
    assert!(drawing(s).model != before.model, "the step is made: {:?}", s.log);
    s.cmdline("U").unwrap();
    assert!(drawing(s).model == before.model, "the step is undone: {:?}", s.log);
}

#[test]
fn fillet_undo_does_not_take_back_an_outside_edit() {
    let mut s = corners();
    s.script("FILLET M 5,0 10,5\n").unwrap();
    let line = outside(&mut s);
    assert_refused(&mut s, line);
}

#[test]
fn chamfer_undo_does_not_take_back_an_outside_edit() {
    let mut s = corners();
    s.script("CHAMFER M 5,0 10,5\n").unwrap();
    let line = outside(&mut s);
    assert_refused(&mut s, line);
}

#[test]
fn fillet_polyline_undo_does_not_take_back_an_outside_edit() {
    let mut s = session(&[]);
    typed(&mut s, &["PLINE 0,0 10,0 10,10", ""]);
    s.script("FILLET R 2 M P 5,0\n").unwrap();
    let line = outside(&mut s);
    assert_refused(&mut s, line);
}

#[test]
fn fillet_undoes_the_corners_made_after_an_outside_edit_and_stops_there() {
    let mut s = corners();
    s.script("FILLET M 5,0 10,5\n").unwrap();
    let line = outside(&mut s);
    let one_corner = drawing(&s);
    s.script("5,10 10,5\n").unwrap();
    assert!(drawing(&s) != one_corner, "the second corner is made");
    s.cmdline("U").unwrap();
    assert!(s.doc().unwrap().model == one_corner.model, "the second corner is undone: {:?}", s.log);
    assert_refused(&mut s, line);
}

#[test]
fn fillet_settings_changed_between_corners_do_not_stop_undo() {
    let mut s = corners();
    let start = drawing(&s);
    s.script("FILLET M 5,0 10,5 R 2 5,10 10,5 T N U U\n").unwrap();
    assert!(s.doc().unwrap().model == start.model, "both corners are undone: {:?}", s.log);
}

#[test]
fn offset_undo_does_not_take_back_an_outside_edit() {
    let mut s = session(&["0,0 10,0"]);
    s.script("OFFSET 2 5,0 M 5,1\n").unwrap();
    let line = outside(&mut s);
    assert_refused(&mut s, line);
}

#[test]
fn trim_undo_does_not_take_back_an_outside_edit() {
    let mut s = session(&["0,-5 0,5", "10,-5 10,5", "-5,0 15,0"]);
    s.script("TRIM 5,0\n").unwrap();
    let line = outside(&mut s);
    assert_refused(&mut s, line);
}

#[test]
fn mocoro_undo_does_not_take_back_an_outside_edit() {
    let mut s = session(&["0,0 10,0"]);
    s.script("MOCORO ALL  0,0 M 10,0\n").unwrap();
    let line = outside(&mut s);
    assert_refused(&mut s, line);
    undoes_a_later_step(&mut s, &["M", "20,0"]);
}

#[test]
fn grip_edit_undo_does_not_take_back_an_outside_edit() {
    let mut s = session(&["0,0 10,0"]);
    let a = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.set_selection(vec![a]);
    let end = s.grips_of(a).unwrap().iter().position(|g| g.x == 10.0 && g.y == 0.0).unwrap();
    s.start_grip_edit(&[(a, end)]).unwrap();
    typed(&mut s, &["B", "0,0", "C", "5,5"]);
    let line = outside(&mut s);
    assert_refused(&mut s, line);
    // Enter after copies still ends the edit.
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
}

#[test]
fn pedit_multiple_undo_does_not_take_back_an_outside_edit() {
    let mut s = session(&[]);
    typed(&mut s, &["PLINE 0,0 10,0 10,10", "", "PLINE 20,0 30,0 30,10", "", "PEDIT", "M", "ALL", "", "W", "0.5"]);
    let line = outside(&mut s);
    assert_refused(&mut s, line);
    undoes_a_later_step(&mut s, &["W", "1"]);
}

fn set_ltscale(s: &mut Session) {
    s.execute("setvar", &json!({ "name": "LTSCALE", "value": 5 })).unwrap();
}

fn ltscale(s: &Session) -> f64 {
    s.doc().unwrap().header.f64("LTSCALE", 1.0)
}

#[test]
fn fillet_undo_keeps_a_setting_changed_from_outside() {
    let mut s = corners();
    let start = drawing(&s);
    s.script("FILLET M 5,0 10,5\n").unwrap();
    set_ltscale(&mut s);
    // Kept in the drawing's parametric settings, not in the header.
    s.execute("setvar", &json!({ "name": "CONSTRAINTINFER", "value": 1 })).unwrap();
    let revision = s.state().unwrap().revision;
    s.cmdline("U").unwrap();
    assert!(s.state().unwrap().revision != revision, "the change is announced");
    assert!(s.doc().unwrap().model == start.model, "the corner is undone: {:?}", s.log);
    assert!(ltscale(&s) == 5.0, "the setting stays");
    assert!(s.doc().unwrap().parametric.settings.infer, "the setting stays");
}

#[test]
fn pedit_multiple_undo_keeps_a_setting_changed_from_outside() {
    let mut s = session(&[]);
    typed(&mut s, &["PLINE 0,0 10,0 10,10", "", "PLINE 20,0 30,0 30,10", "", "PEDIT", "M", "ALL", ""]);
    let start = drawing(&s);
    s.cmdline("W").unwrap();
    s.cmdline("0.5").unwrap();
    set_ltscale(&mut s);
    s.cmdline("U").unwrap();
    assert!(s.doc().unwrap().model == start.model, "the width is undone: {:?}", s.log);
    assert!(ltscale(&s) == 5.0, "the setting stays");
}

#[test]
fn undo_keeps_a_viewport_scale_set_from_outside() {
    let mut s = Session::new();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let r = s.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
    s.execute("mspace", &json!({ "handle": r["viewports"][0] })).unwrap();
    for l in ["0,0 12,0", "10,-2 10,12"] {
        typed(&mut s, &[&format!("LINE {l}"), ""]);
    }
    let start = drawing(&s);
    s.script("FILLET M 5,0 10,5\n").unwrap();
    assert!(drawing(&s).model != start.model, "the corner is made");
    let viewport = Handle::parse_hex(r["viewports"][0].as_str().unwrap()).unwrap();
    let before = s.doc().unwrap().entity(viewport).unwrap().kind.clone();
    s.execute("viewport.set", &json!({ "handle": viewport.hex(), "scale": "1:50" })).unwrap();
    let scaled = s.doc().unwrap().entity(viewport).unwrap().kind.clone();
    assert!(scaled != before, "the scale is set");
    s.cmdline("U").unwrap();
    assert!(s.doc().unwrap().model == start.model, "the corner is undone: {:?}", s.log);
    assert!(s.doc().unwrap().entity(viewport).unwrap().kind == scaled, "the scale stays");
}

/// Two polylines in PEDIT Multiple, after Fit. Returns the first one's handle.
fn fitted_polylines(s: &mut Session) -> Handle {
    typed(s, &["PLINE 0,0 10,0 10,10", "", "PLINE 20,0 30,0 30,10", "", "PEDIT", "M", "ALL", "", "F"]);
    s.doc().unwrap().model.iter().next().unwrap().handle
}

fn vertices(s: &Session, h: Handle) -> Vec<PolyVertex> {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::LwPolyline(p) => p.vertices.clone(),
        _ => panic!("not a polyline"),
    }
}

#[test]
fn pedit_multiple_decurve_keeps_an_outside_move() {
    // Also after the Fit was undone: no step is left, but the vertices for Decurve still are.
    for undo_first in [false, true] {
        let mut s = session(&[]);
        let h = fitted_polylines(&mut s);
        if undo_first {
            s.cmdline("U").unwrap();
        }
        s.execute("move", &json!({ "handles": [h.hex()], "delta": [0, 100] })).unwrap();
        s.cmdline("D").unwrap();
        let v = vertices(&s, h);
        assert!(v.iter().all(|v| v.p.y > 50.0), "the move stays, undo first {undo_first}: {v:?}");
    }
}

#[test]
fn pedit_multiple_decurve_still_restores_after_an_edit_elsewhere() {
    let mut s = session(&[]);
    let h = fitted_polylines(&mut s);
    let fitted = vertices(&s, h).len();
    outside(&mut s);
    s.cmdline("D").unwrap();
    assert!(vertices(&s, h).len() < fitted, "the vertices Fit added are gone");
}

/// One polyline in PEDIT, after a step.
fn one_polyline(s: &mut Session, step: &str) -> Handle {
    typed(s, &["PLINE 0,0 10,0 10,10 20,10", "", "PEDIT 5,0", step]);
    s.doc().unwrap().model.iter().next().unwrap().handle
}

fn move_up(s: &mut Session, h: Handle) {
    s.execute("move", &json!({ "handles": [h.hex()], "delta": [0, 100] })).unwrap();
}

#[test]
fn pedit_undo_does_not_take_back_an_outside_edit_of_the_polyline() {
    for step in ["F", "S", "C"] {
        let mut s = session(&[]);
        let h = one_polyline(&mut s, step);
        move_up(&mut s, h);
        assert_refused(&mut s, h);
        undoes_a_later_step(&mut s, &["R"]);
        assert_refused(&mut s, h);
    }
}

/// An expression typed at PEDIT's prompt runs before its value answers the prompt.
#[test]
fn pedit_undo_does_not_take_back_an_edit_by_an_expression_at_its_prompt() {
    cadcraft_engine::cmd::file::set_entity_codec(cadcraft_engine::cmd::file::EntityCodec {
        groups: cadcraft_io::entity_groups,
        entity: cadcraft_io::entity_from_groups,
    });
    let mut s = session(&[]);
    let h = one_polyline(&mut s, "F");
    let edit = format!(r#"(progn (setq d (entget (handent "{}"))) (entmod (subst '(10 -7.0 3.0) (assoc 10 d) d)) "U")"#, h.hex());
    s.cmdline(&edit).unwrap();
    let v = vertices(&s, h);
    assert_eq!((v[0].p.x, v[0].p.y), (-7.0, 3.0), "{:?}", s.log);
    assert!(s.log.iter().any(|l| l.starts_with("Cannot undo")), "{:?}", s.log);
}

/// The refused Undo is reported as a refused input, which automation and LISP routines see.
#[test]
fn pedit_undo_after_an_outside_edit_is_a_refused_input() {
    let mut s = session(&[]);
    let h = one_polyline(&mut s, "F");
    move_up(&mut s, h);
    let _ = s.take_refusal();
    s.cmdline("U").unwrap();
    let said = s.take_refusal();
    assert!(said.is_some_and(|m| m.starts_with("Cannot undo")), "{:?}", s.log);
    assert!(s.running.is_some(), "the command keeps running");
    // Asking again at the same boundary is refused again.
    s.cmdline("U").unwrap();
    assert!(s.take_refusal().is_some_and(|m| m.starts_with("Cannot undo")), "{:?}", s.log);
}

/// A refused Undo changes nothing: a constraint that waits for an Undo, and fits again, is not
/// put back by it.
#[test]
fn pedit_refused_undo_does_not_put_back_a_waiting_constraint() {
    let mut s = Session::new();
    s.script("PLINE 0,0 10,0\n\nLINE 10,0 10,5\n\nLINE 10,5 20,5\n\n").unwrap();
    let hs: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    s.execute("gccoincident", &json!({ "h1": hs[1].hex(), "p1": "end", "h2": hs[2].hex(), "p2": "start" })).unwrap();
    let shift = |s: &mut Session, h: Handle, by: f64| s.execute("move", &json!({ "handles": [h.hex()], "from": [0, 0], "to": [0, by] })).unwrap();
    s.set_selection(vec![hs[0]]);
    typed(&mut s, &["PEDIT", "J"]);
    s.input(cadcraft_engine::Input::Pick(vec![hs[1]])).unwrap();
    typed(&mut s, &[""]);
    // The Join is undone, but the constraint does not fit while the line is away.
    shift(&mut s, hs[2], 100.0);
    typed(&mut s, &["U"]);
    assert!(s.doc().unwrap().constraints.is_empty());
    // A step, then an edit of the polyline outside: the step is given up.
    typed(&mut s, &["R"]);
    shift(&mut s, hs[0], 100.0);
    shift(&mut s, hs[2], -100.0);
    let before = drawing(&s);
    let _ = s.take_refusal();
    typed(&mut s, &["U"]);
    assert!(s.take_refusal().is_some_and(|m| m.starts_with("Cannot undo")), "{:?}", s.log);
    assert!(drawing(&s) == before, "a refused Undo changes nothing: {:?}", s.log);
}

/// The same for a polyline PEDIT made from a spline: its own check keeps the conversion step, and
/// an Undo that undoes nothing leaves the drawing as it is.
#[test]
fn pedit_undo_that_undoes_nothing_does_not_put_back_a_waiting_constraint_after_a_spline() {
    let mut s = Session::new();
    s.script("LINE 10,0 10,5\n\nLINE 10,5 20,5\n\n").unwrap();
    let lines: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    let r = s.execute("spline", &json!({ "fit": [[0, 0], [5, 3], [10, 0]] })).unwrap();
    let spline = Handle::parse_hex(r.get("handle").unwrap_or(&r["handles"][0]).as_str().unwrap()).unwrap();
    s.execute("gccoincident", &json!({ "h1": lines[0].hex(), "p1": "end", "h2": lines[1].hex(), "p2": "start" })).unwrap();
    let shift = |s: &mut Session, h: Handle, by: f64| s.execute("move", &json!({ "handles": [h.hex()], "from": [0, 0], "to": [0, by] })).unwrap();
    s.set_selection(vec![spline]);
    typed(&mut s, &["PEDIT", "Y", ""]);
    typed(&mut s, &["J"]);
    s.input(cadcraft_engine::Input::Pick(vec![lines[0]])).unwrap();
    typed(&mut s, &[""]);
    // The Join is undone, but the constraint does not fit while the other line is away.
    shift(&mut s, lines[1], 100.0);
    assert!(s.doc().unwrap().constraints.is_empty(), "the Join took the constraint with its line: {:?}", s.log);
    typed(&mut s, &["U"]);
    assert!(s.doc().unwrap().constraints.is_empty());
    // A step, then an edit of the polyline from outside: the step is given up, the conversion stays.
    typed(&mut s, &["R"]);
    shift(&mut s, spline, 100.0);
    shift(&mut s, lines[1], -100.0);
    let before = drawing(&s);
    typed(&mut s, &["U"]);
    assert!(s.log.iter().any(|l| l == "Nothing to undo."), "{:?}", s.log);
    assert!(drawing(&s) == before, "an Undo that undoes nothing changes nothing: {:?}", s.log);
}

#[test]
fn pedit_undo_goes_on_after_a_transparent_command() {
    let mut s = session(&[]);
    let h = one_polyline(&mut s, "S");
    s.cmdline("'SETVAR LTSCALE 2").unwrap();
    s.cmdline("U").unwrap();
    assert_eq!(vertices(&s, h).len(), 4, "{:?}", s.log);
    assert_eq!(s.doc().unwrap().header.f64("LTSCALE", 0.0), 2.0, "the setting stays");
}

#[test]
fn pedit_undo_and_decurve_still_work_after_an_edit_elsewhere() {
    for back in ["U", "D"] {
        let mut s = session(&[]);
        let h = one_polyline(&mut s, "S");
        let line = outside(&mut s);
        s.cmdline(back).unwrap();
        assert_eq!(vertices(&s, h).len(), 4, "{back} gives back the vertices");
        assert!(s.doc().unwrap().entity(line).is_some(), "the outside edit stays");
    }
}

#[test]
fn pedit_decurve_keeps_an_outside_move() {
    let mut s = session(&[]);
    let h = one_polyline(&mut s, "F");
    move_up(&mut s, h);
    s.cmdline("D").unwrap();
    let moved = vertices(&s, h);
    assert!(moved.iter().all(|v| v.p.y > 50.0 && v.bulge == 0.0), "straight, where it was moved: {moved:?}");
    assert!(s.log.iter().any(|l| l.contains("not put back")), "the command line says why: {:?}", s.log);
    // From here on Decurve goes back to the polyline as it was moved.
    typed(&mut s, &["S", "D"]);
    assert_eq!(vertices(&s, h), moved);
}

/// Decurve puts back only vertices, so an outside edit of anything else is no reason to lose them.
#[test]
fn pedit_decurve_restores_the_vertices_after_an_outside_edit_that_leaves_them() {
    for step in ["F", "S"] {
        for edit in [json!({ "width": 2 }), json!({ "closed": true })] {
            let mut s = session(&[]);
            let h = one_polyline(&mut s, step);
            let mut p = edit;
            p["handles"] = json!([h.hex()]);
            s.execute("properties.set", &p).unwrap();
            let EntityKind::LwPolyline(set) = s.doc().unwrap().entity(h).unwrap().kind.clone() else { panic!() };
            s.cmdline("D").unwrap();
            let EntityKind::LwPolyline(now) = s.doc().unwrap().entity(h).unwrap().kind.clone() else { panic!() };
            assert_eq!(now.vertices.len(), 4, "{step} {p}: the vertices drawn");
            assert!((now.const_width, now.closed) == (set.const_width, set.closed), "{step} {p}: the outside edit stays");
            assert!(set.const_width == 2.0 || set.closed, "{step} {p}: the edit is made");
            assert!(!s.log.iter().any(|l| l.contains("not put back")), "{:?}", s.log);
        }
    }
}

#[test]
fn pedit_decurve_keeps_a_move_made_before_the_first_option() {
    let mut s = session(&[]);
    typed(&mut s, &["PLINE 0,0 10,0 10,10 20,10", ""]);
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.set_selection(vec![h]);
    s.cmdline("PEDIT").unwrap();
    move_up(&mut s, h);
    s.cmdline("D").unwrap();
    assert!(vertices(&s, h).iter().all(|v| v.p.y > 50.0), "{:?}", vertices(&s, h));
    assert!(!s.log.iter().any(|l| l.contains("not put back")), "nothing was lost: {:?}", s.log);
}

#[test]
fn pedit_undo_does_not_bring_back_a_polyline_erased_from_outside() {
    let mut s = session(&[]);
    let h = one_polyline(&mut s, "S");
    let splined = (**s.doc().unwrap().entity(h).unwrap()).clone();
    s.execute("erase", &json!({ "handles": [h.hex()] })).unwrap();
    for option in ["U", "D"] {
        let _ = s.cmdline(option);
        assert!(s.doc().unwrap().entity(h).is_none(), "{option} leaves it erased");
        assert!(s.running.is_some(), "the command keeps running");
    }
    // Brought back as it was, its steps still fit.
    s.doc_mut().unwrap().model.push(splined);
    s.cmdline("U").unwrap();
    assert_eq!(vertices(&s, h).len(), 4);
}

/// A spline from 0,0 to 10,0 in SPLINEDIT.
fn one_spline(s: &mut Session) -> Handle {
    let r = s.execute("spline", &json!({ "fit": [[0, 0], [5, 3], [10, 0]] })).unwrap();
    let h = Handle::parse_hex(r.get("handle").unwrap_or(&r["handles"][0]).as_str().unwrap()).unwrap();
    typed(s, &["SPLINEDIT 0,0"]);
    h
}

#[test]
fn splinedit_undo_does_not_take_back_an_outside_edit_of_the_spline() {
    for step in [&["C"][..], &["F", "M", "0,2", "X", "X"], &["E", "M", "0,2", "X", "X"]] {
        let mut s = session(&[]);
        let h = one_spline(&mut s);
        typed(&mut s, step);
        move_up(&mut s, h);
        let _ = s.take_refusal();
        assert_refused(&mut s, h);
        assert!(s.take_refusal().is_some_and(|m| m.starts_with("Cannot undo")), "{step:?}: {:?}", s.log);
        undoes_a_later_step(&mut s, &["R"]);
        assert_refused(&mut s, h);
    }
}

/// The spline is edited from outside while the command asks for a control point's new place.
#[test]
fn splinedit_undo_stops_at_an_outside_edit_made_at_a_nested_prompt() {
    let mut s = session(&[]);
    let h = one_spline(&mut s);
    typed(&mut s, &["E", "M", "0,2"]);
    move_up(&mut s, h);
    let moved = drawing(&s);
    typed(&mut s, &["0,105", "X", "X"]);
    assert!(drawing(&s).model != moved.model, "the later step is made: {:?}", s.log);
    s.cmdline("U").unwrap();
    assert!(drawing(&s).model == moved.model, "the later step is undone: {:?}", s.log);
    assert_refused(&mut s, h);
}

#[test]
fn splinedit_undo_still_works_after_an_edit_elsewhere() {
    let mut s = session(&[]);
    let h = one_spline(&mut s);
    let drawn = s.doc().unwrap().entity(h).unwrap().kind.clone();
    typed(&mut s, &["C"]);
    let line = outside(&mut s);
    s.cmdline("U").unwrap();
    assert!(s.doc().unwrap().entity(h).unwrap().kind == drawn, "the step is undone: {:?}", s.log);
    assert!(s.doc().unwrap().entity(line).is_some(), "the outside edit stays");
}

/// A spline in SPLINEDIT that a line on layer TMP was joined into, and the drawing from before the
/// Join.
fn joined_spline(s: &mut Session) -> (Handle, Drawing) {
    s.execute("layer.new", &json!({ "name": "TMP" })).unwrap();
    s.execute("line", &json!({ "points": [[10, 0], [20, 0]] })).unwrap();
    let line = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.execute("properties.set", &json!({ "handles": [line.hex()], "layer": "TMP" })).unwrap();
    let h = one_spline(s);
    let apart = drawing(s);
    typed(s, &["J", "15,0", ""]);
    assert!(s.doc().unwrap().entity(line).is_none(), "the line is joined in: {:?}", s.log);
    (h, apart)
}

#[test]
fn splinedit_undo_of_a_join_does_not_take_back_an_outside_edit() {
    let mut s = session(&[]);
    let (h, _) = joined_spline(&mut s);
    move_up(&mut s, h);
    // The line does not come back either: the refused Undo changes nothing.
    assert_refused(&mut s, h);
}

/// The layer of the joined line was deleted meanwhile: the Join stays until the line can return.
#[test]
fn splinedit_undo_keeps_a_join_whose_object_cannot_come_back() {
    let mut s = session(&[]);
    let (_, apart) = joined_spline(&mut s);
    s.execute("layer.delete", &json!({ "name": "TMP" })).unwrap();
    let before = drawing(&s);
    s.cmdline("U").unwrap();
    assert!(s.log.iter().any(|l| l.contains("cannot come back")), "{:?}", s.log);
    assert!(drawing(&s) == before, "a refused Undo changes nothing");
    s.execute("layer.new", &json!({ "name": "TMP" })).unwrap();
    s.cmdline("U").unwrap();
    let doc = s.doc().unwrap();
    assert_eq!(doc.model.len(), 2, "the line is back: {:?}", s.log);
    for e in apart.model.iter() {
        assert_eq!(doc.entity(e.handle).map(|now| &now.kind), Some(&e.kind));
    }
}

fn keeps_outside_move(script: &str, later: &[&str]) {
    let mut s = Session::new();
    s.script(script).unwrap();
    let h = s.doc().unwrap().model.last().unwrap().handle;
    s.execute("move", &json!({"handles":[h.hex()], "from":[0,0], "to":[0,100]})).unwrap();
    assert_refused(&mut s, h);
    assert!(s.take_refusal().is_some_and(|reason| reason.starts_with("Cannot undo")));
    undoes_a_later_step(&mut s, later);
    assert_refused(&mut s, h);
    assert!(s.take_refusal().is_some_and(|reason| reason.starts_with("Cannot undo")));
}

#[test]
fn lengthen_keeps_outside_move() {
    keeps_outside_move("LINE 0,0 10,0\n\nLENGTHEN DE 5 8,0\n", &["12,100"]);
}

#[test]
fn textedit_keeps_outside_move() {
    keeps_outside_move("TEXT 0,0 5 0 HELLO\n\nTEXTEDIT 1,1\nWORLD\n", &["1,101", "NEXT"]);
}

#[test]
fn single_object_undo_keeps_an_unrelated_line() {
    for (create, edit) in [("LINE 0,0 10,0\n\n", "LENGTHEN DE 5 8,0\n"), ("TEXT 0,0 5 0 HELLO\n\n", "TEXTEDIT 1,1\nWORLD\n")] {
        let mut s = Session::new();
        s.script(create).unwrap();
        let original = s.doc().unwrap().model.last().unwrap().clone();
        s.script(edit).unwrap();
        let line = outside(&mut s);
        assert_ne!(s.doc().unwrap().entity(original.handle).unwrap().kind, original.kind);
        s.cmdline("U").unwrap();
        assert_eq!(s.doc().unwrap().entity(original.handle).unwrap().kind, original.kind);
        assert!(s.doc().unwrap().entity(line).is_some());
    }
}

/// A polyline broken in PEDIT, still at the option menu: the drawing before the Break, the
/// polyline and the piece split off.
fn broken_polyline(s: &mut Session) -> (Drawing, Handle, Handle) {
    typed(s, &["PLINE 0,0 10,0 20,0 30,0", ""]);
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.set_selection(vec![h]);
    let whole = drawing(s);
    typed(s, &["PEDIT", "E", "N", "B", "N", "G", "X"]);
    let piece = s.doc().unwrap().model.iter().map(|e| e.handle).find(|p| *p != h).expect("the Break splits a piece off");
    (whole, h, piece)
}

#[test]
fn pedit_undo_of_a_break_does_not_take_back_an_outside_edit_of_the_piece() {
    let edits = [("move", json!({ "delta": [0, 100] })), ("properties.set", json!({ "color": 1 })), ("erase", json!({}))];
    for (command, params) in edits {
        // The edit is noticed right after it, and also with a later step in between.
        for later_step in [false, true] {
            let mut s = session(&[]);
            let (_, _, piece) = broken_polyline(&mut s);
            let made = s.doc().unwrap().entity(piece).cloned();
            let mut p = params.clone();
            p["handles"] = json!([piece.hex()]);
            s.execute(command, &p).unwrap();
            let edited = drawing(&s);
            assert!(edited.entity(piece) != made.as_ref(), "{command}: the piece is edited");
            if later_step {
                undoes_a_later_step(&mut s, &["W", "1"]);
            }
            // Asked twice: a refused Undo is still refused the next time.
            for _ in 0..2 {
                let _ = s.take_refusal();
                s.cmdline("U").unwrap();
                assert!(s.take_refusal().is_some_and(|m| m.starts_with("Cannot undo")), "{command}: {:?}", s.log);
                assert!(drawing(&s).model == edited.model, "{command}: the piece keeps its edit and the Break stays");
                assert!(s.running.is_some(), "the command keeps running");
            }
        }
    }
}

/// Only an edit of the piece stops the Undo: not one elsewhere, and not the command's own Join of
/// the piece, once that is undone.
#[test]
fn pedit_undo_of_a_break_goes_on_when_the_piece_is_as_it_was() {
    let mut s = session(&[]);
    let (whole, h, piece) = broken_polyline(&mut s);
    let line = outside(&mut s);
    s.cmdline("U").unwrap();
    assert!(s.doc().unwrap().entity(piece).is_none(), "the piece is erased: {:?}", s.log);
    assert!(s.doc().unwrap().entity(h) == whole.entity(h), "the polyline is whole again");
    assert!(s.doc().unwrap().entity(line).is_some(), "the outside edit stays");

    let mut s = session(&[]);
    typed(&mut s, &["PLINE 0,0 10,0 20,0 30,0", ""]);
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.set_selection(vec![h]);
    let whole = drawing(&s);
    // Break at one vertex splits without a gap, so the piece can be joined again.
    typed(&mut s, &["PEDIT", "E", "N", "B", "G", "X"]);
    let broken = drawing(&s);
    let piece = broken.model.iter().map(|e| e.handle).find(|p| *p != h).expect("the Break splits a piece off");
    typed(&mut s, &["J"]);
    s.input(cadcraft_engine::Input::Pick(vec![piece])).unwrap();
    typed(&mut s, &[""]);
    assert!(s.doc().unwrap().entity(piece).is_none(), "the piece is joined: {:?}", s.log);
    typed(&mut s, &["U"]);
    assert!(drawing(&s).model == broken.model, "the Join is undone: {:?}", s.log);
    typed(&mut s, &["U"]);
    assert!(drawing(&s).model == whole.model, "the Break is undone: {:?}", s.log);
}
