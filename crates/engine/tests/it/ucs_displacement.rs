//! A displacement the user types is a vector in the current UCS, not a place: the UCS origin is
//! not added to it, and the UCS axes turn it. MOVE and COPY (the Displacement option, Enter at
//! the base point prompt, and Enter at the second point prompt, which takes the base point as the
//! displacement) and STRETCH.
//!
//! Every expectation is worked out from the test's own inputs: the UCS at (10, 20), optionally
//! turned 90 degrees (its X axis then points along world +Y, its Y axis along world -X).

use cadcraft_engine::Input;
use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Space};
use cadcraft_engine::geom::Vec2;
use serde_json::json;

type Line = ((f64, f64), (f64, f64));

/// Every line as ((ax, ay), (bx, by)), sorted by the first y then x.
fn lines(s: &Session) -> Vec<Line> {
    let mut v: Vec<_> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(((l.a.x, l.a.y), (l.b.x, l.b.y))) } else { None })
        .collect();
    v.sort_by(|a, b| a.0.1.total_cmp(&b.0.1).then(a.0.0.total_cmp(&b.0.0)));
    v
}

fn same(got: &[Line], want: &[Line]) {
    assert_eq!(got.len(), want.len(), "{got:?} against {want:?}");
    for (g, w) in got.iter().zip(want) {
        let ok = (g.0.0 - w.0.0).abs() < 1e-9 && (g.0.1 - w.0.1).abs() < 1e-9 && (g.1.0 - w.1.0).abs() < 1e-9 && (g.1.1 - w.1.1).abs() < 1e-9;
        assert!(ok, "{got:?} against {want:?}");
    }
}

/// A line from world (0, 0) to (10, 0), then the UCS moved to (10, 20) and turned `deg` degrees.
fn session(deg: f64) -> Session {
    let mut s = Session::new();
    s.new_drawing(false);
    s.settings.osmode = 0;
    s.settings.otrack = false;
    s.settings.polarmode = false;
    s.settings.orthomode = false;
    s.settings.snapmode = false;
    s.cmdline("LINE 0,0 10,0").unwrap();
    s.cmdline("").unwrap();
    s.execute("ucs", &json!({"option": "origin", "origin": [10, 20]})).unwrap();
    if deg != 0.0 {
        s.execute("ucs", &json!({"option": "z", "angle": deg})).unwrap();
    }
    s
}

const SOURCE: Line = ((0.0, 0.0), (10.0, 0.0));

fn moved(dx: f64, dy: f64) -> Line {
    ((dx, dy), (10.0 + dx, dy))
}

/// Select the line (`ALL`) and finish the selection, then run the rest of `tail`.
fn run(s: &mut Session, command: &str, tail: &str) {
    s.script(&format!("{command} ALL\n\n{tail}")).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
}

#[test]
fn typed_displacement_with_the_ucs_origin_moved() {
    // The origin is not added: `1,0` is one unit along X.
    let mut s = session(0.0);
    run(&mut s, "MOVE", "D 1,0\n");
    same(&lines(&s), &[moved(1.0, 0.0)]);
    let mut s = session(0.0);
    run(&mut s, "COPY", "D 1,0\n");
    same(&lines(&s), &[SOURCE, moved(1.0, 0.0)]);
    // Enter at the base point prompt asks for the displacement too.
    let mut s = session(0.0);
    run(&mut s, "COPY", "\n2,3\n");
    same(&lines(&s), &[SOURCE, moved(2.0, 3.0)]);
}

#[test]
fn typed_displacement_with_the_ucs_turned() {
    // UCS X is world +Y, UCS Y is world -X: (1, 0) is world (0, 1), (2, 3) is world (-3, 2).
    let mut s = session(90.0);
    run(&mut s, "MOVE", "D 1,0\n");
    same(&lines(&s), &[moved(0.0, 1.0)]);
    let mut s = session(90.0);
    run(&mut s, "COPY", "D 2,3\n");
    same(&lines(&s), &[SOURCE, ((-3.0, 2.0), (7.0, 2.0))]);
}

#[test]
fn a_picked_point_at_the_displacement_prompt_is_left_as_it_was() {
    // Not part of the fix (no public source says how a click reads here): a click at world
    // (11, 20) still moves the objects by that world point.
    let mut s = session(0.0);
    s.script("MOVE ALL\n\nD").unwrap();
    s.input(Input::Point(Vec2::new(11.0, 20.0))).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    same(&lines(&s), &[moved(11.0, 20.0)]);
}

#[test]
fn a_world_prefixed_displacement_is_a_world_vector() {
    let mut s = session(90.0);
    run(&mut s, "MOVE", "D *1,0\n");
    same(&lines(&s), &[moved(1.0, 0.0)]);
}

#[test]
fn enter_at_the_second_point_takes_the_first_point_as_the_displacement() {
    let mut s = session(0.0);
    run(&mut s, "MOVE", "1,0\n\n");
    same(&lines(&s), &[moved(1.0, 0.0)]);
    let mut s = session(0.0);
    run(&mut s, "COPY", "1,0\n\n");
    same(&lines(&s), &[SOURCE, moved(1.0, 0.0)]);
    // Turned: the base point (2, 3) is the vector (2, 3) along the UCS axes.
    let mut s = session(90.0);
    run(&mut s, "MOVE", "2,3\n\n");
    same(&lines(&s), &[((-3.0, 2.0), (7.0, 2.0))]);
}

#[test]
fn two_points_still_give_their_difference() {
    // (3, 4) - (1, 1) = (2, 3) along the UCS axes; the origin and the turn change nothing about
    // the difference's length, only its direction.
    let mut s = session(0.0);
    run(&mut s, "MOVE", "1,1 3,4\n");
    same(&lines(&s), &[moved(2.0, 3.0)]);
    let mut s = session(90.0);
    run(&mut s, "MOVE", "1,1 3,4\n");
    same(&lines(&s), &[((-3.0, 2.0), (7.0, 2.0))]);
}

#[test]
fn stretch_displacement_in_a_moved_ucs() {
    // The crossing window (world corners) takes the right end only.
    let mut s = session(0.0);
    s.script("STRETCH C *12,1 *8,-1\n\nD 3,4\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    same(&lines(&s), &[((0.0, 0.0), (13.0, 4.0))]);
    // Enter at the second point: the base point is the displacement.
    let mut s = session(0.0);
    s.script("STRETCH C *12,1 *8,-1\n\n2,0\n\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    same(&lines(&s), &[((0.0, 0.0), (12.0, 0.0))]);
    // Turned, the displacement (3, 4) is world (-4, 3).
    let mut s = session(90.0);
    s.script("STRETCH C *12,1 *8,-1\n\nD 3,4\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    same(&lines(&s), &[((0.0, 0.0), (6.0, 3.0))]);
}

#[test]
fn ncopy_takes_the_first_point_as_the_displacement_in_a_moved_ucs() {
    let mut s = Session::new();
    s.new_drawing(false);
    s.settings.osmode = 0;
    let a = s.execute("line", &json!({"points": [[0, 0], [1, 0]]})).unwrap();
    let a = a["handle"].as_str().or_else(|| a["handles"][0].as_str()).unwrap().to_string();
    s.execute("block", &json!({"name": "PART", "base": [0, 0], "handles": [a], "keep": "delete"})).unwrap();
    s.execute("insert", &json!({"name": "PART", "at": [10, 10], "rotation": 90})).unwrap();
    s.execute("ucs", &json!({"option": "origin", "origin": [10, 20]})).unwrap();
    // The nested line runs from world (10, 10) to (10, 11); a base point of (1, 0) and Enter
    // copy it one unit along UCS X.
    s.script("NCOPY *10,10.5\n\n1,0\n\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let all: Vec<_> = s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some((l.a, l.b)) } else { None }).collect();
    let copy = *all.last().unwrap();
    assert!(copy.0.xy().dist(Vec2::new(11.0, 10.0)) < 1e-9 && copy.1.xy().dist(Vec2::new(11.0, 11.0)) < 1e-9, "{copy:?}");
}

#[test]
fn ncopy_keeps_its_own_base_displacement_after_a_second_point_is_refused() {
    // The nested line runs from world (10, 10) to (10, 11) and the base point `1,0` is typed. The
    // space NCOPY copies into is made one the drawing does not have, so the typed second point
    // `3,0` is refused (NCOPY stays at its prompt), then model space is back. Enter then still
    // takes the base point as the vector (1, 0), not the refused point's, nor the world base point.
    let mut s = Session::new();
    s.new_drawing(false);
    s.settings.osmode = 0;
    let a = s.execute("line", &json!({"points": [[0, 0], [1, 0]]})).unwrap();
    let a = a["handle"].as_str().or_else(|| a["handles"][0].as_str()).unwrap().to_string();
    s.execute("block", &json!({"name": "PART", "base": [0, 0], "handles": [a], "keep": "delete"})).unwrap();
    s.execute("insert", &json!({"name": "PART", "at": [10, 10], "rotation": 90})).unwrap();
    s.execute("ucs", &json!({"option": "origin", "origin": [10, 20]})).unwrap();
    s.script("NCOPY *10,10.5\n\n1,0\n").unwrap();
    s.state_mut().unwrap().space = Space::Paper("Gone".into());
    s.cmdline("3,0").unwrap();
    assert!(s.running.is_some(), "the second point was refused and NCOPY still prompts");
    s.state_mut().unwrap().space = Space::Model;
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let all: Vec<_> = s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some((l.a, l.b)) } else { None }).collect();
    assert_eq!(all.len(), 1, "one copy: {all:?}");
    let copy = all[0];
    assert!(copy.0.xy().dist(Vec2::new(11.0, 10.0)) < 1e-9 && copy.1.xy().dist(Vec2::new(11.0, 11.0)) < 1e-9, "{copy:?}");
}

#[test]
fn a_lisp_command_string_is_read_as_the_typed_vector() {
    // A string argument of `command` is typed text, read as the vector.
    let mut s = session(0.0);
    s.lisp_eval("(command \"_.MOVE\" \"_ALL\" \"\" \"_D\" \"1,0\")", false, true, Vec::new()).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    same(&lines(&s), &[moved(1.0, 0.0)]);
}

#[test]
fn a_routine_resumed_after_a_typed_displacement_reads_its_own_points_as_places() {
    // The routine pauses at MOVE's Displacement prompt; once `1,0` is typed it runs a COPY whose
    // base point `5,5`, with Enter at the second point, is the vector (5, 5).
    let mut s = session(0.0);
    s.lisp_eval("(defun c:t () (command \"_.MOVE\" \"_ALL\" \"\" \"_D\" pause \"_.COPY\" \"_ALL\" \"\" \"5,5\" \"\"))", false, true, Vec::new())
        .unwrap();
    s.lisp_eval("(c:t)", false, false, Vec::new()).unwrap();
    s.cmdline("1,0").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    same(&lines(&s), &[moved(1.0, 0.0), moved(6.0, 5.0)]);
}

#[test]
fn a_picked_first_point_taken_as_the_displacement_is_left_as_it_was() {
    // Not part of the fix: a clicked base point followed by Enter still moves the objects by that
    // world point, where the typed `1,0` of the test above is the vector (1, 0).
    let mut s = session(0.0);
    s.script("MOVE ALL\n\n").unwrap();
    s.input(Input::Point(Vec2::new(5.0, 6.0))).unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    same(&lines(&s), &[moved(5.0, 6.0)]);
}

#[test]
fn a_point_made_by_from_is_a_place_even_after_typed_text() {
    // FROM 5,5 is the world point (15, 25) and `@2,0` goes along the UCS X axis from it. As the
    // first point with Enter it is used as the world point it is, as before.
    let mut s = session(0.0);
    run(&mut s, "MOVE", "FROM 5,5 @2,0\n\n");
    same(&lines(&s), &[moved(17.0, 25.0)]);
}

#[test]
fn a_lisp_point_list_after_typed_text_is_a_place() {
    // The routine reads `1,0` with getpoint, then moves with that point as the first point and
    // Enter: the point list is the world point (11, 20), not a typed vector.
    let mut s = session(0.0);
    s.lisp_eval("(defun c:u () (setq p (getpoint)) (command \"_.MOVE\" \"_ALL\" \"\" p \"\"))", false, true, Vec::new()).unwrap();
    s.lisp_eval("(c:u)", false, false, Vec::new()).unwrap();
    s.cmdline("1,0").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    same(&lines(&s), &[moved(11.0, 20.0)]);
}

#[test]
fn a_typed_displacement_keeps_its_z_in_lastpoint() {
    // `1,0,5` names the world point (11, 20, 5) (the UCS origin is at z = 0): LASTPOINT keeps the
    // Z, as it does for a typed point at any other prompt.
    let mut s = session(0.0);
    run(&mut s, "COPY", "D 1,0,5\n");
    let v = cadcraft_engine::sysvars::get(&s, "LASTPOINT").unwrap();
    let got = (v[0].as_f64().unwrap(), v[1].as_f64().unwrap(), v[2].as_f64().unwrap());
    assert!((got.0 - 11.0).abs() < 1e-9 && (got.1 - 20.0).abs() < 1e-9 && (got.2 - 5.0).abs() < 1e-9, "{got:?}");
}

#[test]
fn a_relative_point_with_nothing_after_it_is_the_last_point() {
    // The last point is the world (10, 0), the end of the line drawn by `session`. `@`, `*@` and
    // `@*` name it at the base point prompt; with Enter it is the displacement, as before.
    for text in ["@", "*@", "@*"] {
        let mut s = session(0.0);
        run(&mut s, "MOVE", &format!("{text}\n\n"));
        same(&lines(&s), &[moved(10.0, 0.0)]);
    }
    // At the Displacement prompt the same forms are the last point too.
    for text in ["@", "*@", "@*"] {
        let mut s = session(0.0);
        run(&mut s, "MOVE", &format!("D {text}\n"));
        same(&lines(&s), &[moved(10.0, 0.0)]);
    }
}

#[test]
fn a_transparent_command_between_the_base_point_and_enter_leaves_the_typed_base_alone() {
    // The base point `1,0` is typed, then PAN is run transparently with two picked points, then
    // Enter: the base point is still the typed vector (1, 0).
    let mut s = session(0.0);
    s.script("MOVE ALL\n\n1,0\n").unwrap();
    s.cmdline("'PAN").unwrap();
    s.input(Input::Point(Vec2::new(30.0, 30.0))).unwrap();
    s.input(Input::Point(Vec2::new(31.0, 30.0))).unwrap();
    // The first Enter ends PAN, the second answers MOVE.
    s.cmdline("").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    same(&lines(&s), &[moved(1.0, 0.0)]);
}

#[test]
fn enter_after_undoing_the_only_placement_still_takes_the_typed_base_as_the_vector() {
    // COPY with the base point `1,0` typed, one copy placed by a pick, then Undo takes it back:
    // Enter at the second point prompt is again "use first point as displacement", the vector (1, 0).
    let mut s = session(0.0);
    s.script("COPY ALL\n\n1,0\n").unwrap();
    s.input(Input::Point(Vec2::new(40.0, 40.0))).unwrap();
    assert_eq!(lines(&s).len(), 2, "the placement made a copy");
    s.cmdline("Undo").unwrap();
    assert_eq!(lines(&s).len(), 1, "Undo took the copy back");
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    same(&lines(&s), &[SOURCE, moved(1.0, 0.0)]);
}

#[test]
fn stretch_keeps_its_own_base_displacement_after_a_second_point_is_refused() {
    // Two lines, both crossing-selected at their right ends; the base point `2,0` is typed. The
    // first line is taken out of the drawing, so the second point `3,0` is refused (STRETCH stays
    // at its prompt), then put back. Enter then still takes the base point as the vector (2, 0) for both lines, not the
    // refused point's, nor the world base point.
    let mut s = session(0.0);
    s.cmdline("LINE *0,2 *10,2").unwrap();
    s.cmdline("").unwrap();
    s.script("STRETCH C *12,3 *8,-1\n\n2,0\n").unwrap();
    let first = s
        .doc()
        .unwrap()
        .model
        .iter()
        .find_map(|e| if let EntityKind::Line(l) = &e.kind { (l.a.y == 0.0).then_some(e.handle) } else { None })
        .unwrap();
    let removed = s.doc_mut().unwrap().remove_entity(first).unwrap();
    s.cmdline("3,0").unwrap();
    assert!(s.running.is_some(), "the second point was refused and STRETCH still prompts");
    // The line is back (a refusal that passes), and Enter is answered.
    s.doc_mut().unwrap().model.push((*removed).clone());
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    same(&lines(&s), &[((0.0, 0.0), (12.0, 0.0)), ((0.0, 2.0), (12.0, 2.0))]);
}

#[test]
fn stretch_writes_nothing_when_a_selected_object_has_gone() {
    // Two lines crossing-selected; the line at y = 2 (selected second) is erased while STRETCH
    // waits for the second point. Enter must refuse before the first line is moved, and the
    // refusal keeps STRETCH at its prompt. Put the line back and Enter moves both.
    let mut s = session(0.0);
    s.cmdline("LINE *0,2 *10,2").unwrap();
    s.cmdline("").unwrap();
    s.script("STRETCH C *12,3 *8,-1\n\n2,0\n").unwrap();
    let second = s
        .doc()
        .unwrap()
        .model
        .iter()
        .find_map(|e| if let EntityKind::Line(l) = &e.kind { (l.a.y == 2.0).then_some(e.handle) } else { None })
        .unwrap();
    let removed = s.doc_mut().unwrap().remove_entity(second).unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_some(), "the selection was refused and STRETCH still prompts");
    same(&lines(&s), &[((0.0, 0.0), (10.0, 0.0))]);
    s.doc_mut().unwrap().model.push((*removed).clone());
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    same(&lines(&s), &[((0.0, 0.0), (12.0, 0.0)), ((0.0, 2.0), (12.0, 2.0))]);
}
