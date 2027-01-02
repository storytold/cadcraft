//! Hot-grip options, typed at the command line as AutoCAD's grip modes take them: Base point,
//! Copy, Undo, Reference and eXit; Enter cycles the modes; several grips can be hot at once.
//! A whole grip edit, copies included, is one undo step.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::{Vec2, Vec3};
use serde_json::json;

fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> Handle {
    let r = s.execute("line", &json!({ "points": [a, b] })).unwrap();
    Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap()
}

fn lines(s: &Session) -> Vec<(Vec2, Vec2)> {
    let d = s.doc().unwrap();
    d.model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Line(l) => Some((l.a.xy(), l.b.xy())),
            _ => None,
        })
        .collect()
}

fn ends(s: &Session, h: Handle) -> (Vec2, Vec2) {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Line(l) => (l.a.xy(), l.b.xy()),
        k => panic!("not a line: {k:?}"),
    }
}

fn near(p: Vec2, x: f64, y: f64) -> bool {
    p.near(Vec2::new(x, y), 1e-9)
}

fn grip_index(s: &Session, h: Handle, x: f64, y: f64) -> usize {
    s.grips_of(h).unwrap().iter().position(|g| near(*g, x, y)).unwrap()
}

fn typed(s: &mut Session, inputs: &[&str]) {
    for t in inputs {
        s.cmdline(t).unwrap();
    }
}

#[test]
fn base_point_copy_and_undo_make_one_undo_step() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.set_selection(vec![a]);
    let undo = s.state().unwrap().undo.len();
    s.start_grip_edit(&[(a, grip_index(&s, a, 10.0, 0.0))]).unwrap();
    assert!(s.prompt_text().contains("** STRETCH ** Specify stretch point or [Base point/Copy/Undo/Lengthen/eXit]"), "{}", s.prompt_text());

    // Base point 0,0, then Copy: each point stretches a new copy by (point - base).
    typed(&mut s, &["B", "0,0", "C", "5,5", "0,5", "0,9"]);
    assert_eq!(lines(&s).len(), 4, "the original and three copies");
    // Undo takes back the last copy only.
    typed(&mut s, &["U"]);
    assert_eq!(lines(&s).len(), 3);
    assert!(s.running.is_some(), "Copy mode carries on");
    // Enter after copies ends the edit.
    typed(&mut s, &[""]);
    assert!(s.running.is_none());
    let ls = lines(&s);
    assert!(near(ends(&s, a).1, 10.0, 0.0), "the original stays");
    assert!(ls.iter().any(|(p, q)| near(*p, 0.0, 0.0) && near(*q, 15.0, 5.0)), "{ls:?}");
    assert!(ls.iter().any(|(p, q)| near(*p, 0.0, 0.0) && near(*q, 10.0, 5.0)), "{ls:?}");
    assert_eq!(s.state().unwrap().undo.len(), undo + 1, "one undo step for the whole edit");
    s.undo().unwrap();
    assert_eq!(lines(&s).len(), 1);
}

#[test]
fn enter_cycles_the_modes_and_typed_values_apply() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.set_selection(vec![a]);
    s.start_grip_edit(&[(a, 0)]).unwrap();
    typed(&mut s, &[""]);
    assert!(s.prompt_text().contains("** MOVE **"), "{}", s.prompt_text());
    typed(&mut s, &[""]);
    assert!(s.prompt_text().contains("** ROTATE ** Specify rotation angle or [Base point/Copy/Undo/Reference/eXit]"), "{}", s.prompt_text());
    // A typed angle rotates about the grip; without Copy the edit ends.
    typed(&mut s, &["90"]);
    assert!(s.running.is_none());
    let (p, q) = ends(&s, a);
    assert!(near(p, 0.0, 0.0) && near(q, 0.0, 10.0), "{p:?} {q:?}");

    // SCALE takes a typed factor; MIRROR a second point; after MIRROR comes STRETCH again.
    s.start_grip_edit(&[(a, 0)]).unwrap();
    typed(&mut s, &["", "", "", "2"]);
    assert!(near(ends(&s, a).1, 0.0, 20.0), "{:?}", ends(&s, a));
    s.start_grip_edit(&[(a, 0)]).unwrap();
    typed(&mut s, &["", "", "", ""]);
    assert!(s.prompt_text().contains("** MIRROR ** Specify second point"), "{}", s.prompt_text());
    typed(&mut s, &[""]);
    assert!(s.prompt_text().contains("** STRETCH **"), "{}", s.prompt_text());
    // eXit leaves the objects as they are.
    typed(&mut s, &["X"]);
    assert!(s.running.is_none());
    assert!(near(ends(&s, a).1, 0.0, 20.0));
}

#[test]
fn reference_rotate_and_scale() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.set_selection(vec![a]);
    // ROTATE Reference: from 45° to 90° turns by 45°.
    s.start_grip_edit(&[(a, 0)]).unwrap();
    typed(&mut s, &["", "", "R", "45", "90"]);
    let q = ends(&s, a).1;
    let r = std::f64::consts::FRAC_1_SQRT_2 * 10.0;
    assert!(near(q, r, r), "{q:?}");

    // SCALE Reference with two points: reference length 5 (two points), new length 10.
    let b = line(&mut s, [0.0, 0.0], [4.0, 0.0]);
    s.set_selection(vec![b]);
    s.start_grip_edit(&[(b, 0)]).unwrap();
    typed(&mut s, &["", "", "", "R", "0,0", "5,0", "10"]);
    assert!(near(ends(&s, b).1, 8.0, 0.0), "{:?}", ends(&s, b));
    assert!(s.running.is_none());
}

#[test]
fn move_with_base_point_and_copy_on_the_selection() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let b = line(&mut s, [0.0, 5.0], [10.0, 5.0]);
    s.set_selection(vec![a, b]);
    s.start_grip_edit(&[(a, 0)]).unwrap();
    // MOVE, Copy: both selected lines are copied by each displacement.
    typed(&mut s, &["", "C", "0,20", "0,40", "X"]);
    assert!(s.running.is_none());
    assert_eq!(lines(&s).len(), 6);
    assert!(near(ends(&s, a).0, 0.0, 0.0), "the originals stay");
}

#[test]
fn several_hot_grips_stretch_together() {
    let mut s = Session::new();
    s.execute("pline", &json!({ "vertices": [[0, 0], [10, 0], [10, 10], [0, 10]], "closed": true })).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.set_selection(vec![h]);
    let (i, j) = (grip_index(&s, h, 10.0, 0.0), grip_index(&s, h, 10.0, 10.0));
    s.start_grip_edit(&[(h, i), (h, j)]).unwrap();
    typed(&mut s, &["15,0"]);
    assert!(s.running.is_none());
    let g = s.grips_of(h).unwrap();
    assert!(g.iter().any(|p| near(*p, 15.0, 0.0)) && g.iter().any(|p| near(*p, 15.0, 10.0)), "{g:?}");

    // Typed: GRIP, pick the hot grips, Enter, then the stretch point.
    typed(&mut s, &["GRIP", "0,0", "0,10", "", "-5,0"]);
    assert!(s.running.is_none());
    let g = s.grips_of(h).unwrap();
    assert!(g.iter().any(|p| near(*p, -5.0, 0.0)) && g.iter().any(|p| near(*p, -5.0, 10.0)), "{g:?}");

    // JSON: grip.stretch with several grips.
    let (i, j) = (grip_index(&s, h, 15.0, 0.0), grip_index(&s, h, 15.0, 10.0));
    s.execute("grip.stretch", &json!({ "grips": [[h.hex(), i], [h.hex(), j]], "delta": [5, 0] })).unwrap();
    let g = s.grips_of(h).unwrap();
    assert!(g.iter().any(|p| near(*p, 20.0, 0.0)) && g.iter().any(|p| near(*p, 20.0, 10.0)), "{g:?}");
}

#[test]
fn bad_grips_are_errors_not_panics() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.set_selection(vec![a]);
    assert!(s.start_grip_edit(&[]).is_err());
    assert!(s.start_grip_edit(&[(a, 99)]).is_err());
    assert!(s.start_grip_edit(&[(Handle(0xFFFF), 0)]).is_err());
    for p in [
        json!({ "grips": "x" }),
        json!({ "grips": [] , "delta": [1, 0] }),
        json!({ "grips": [[a.hex()]], "delta": [1, 0] }),
        json!({ "grips": [[a.hex(), -1]], "delta": [1, 0] }),
        json!({ "grips": [[a.hex(), 0]], "delta": [f64::MAX, 0] }),
        json!({ "grips": [[a.hex(), 0]] }),
    ] {
        let _ = s.execute("grip.stretch", &p);
    }
    assert!(s.execute("grip", &json!({})).is_err());
    // Typed GRIP away from any grip re-prompts; nonsense at the mode prompt too.
    typed(&mut s, &["GRIP", "50,50"]);
    assert!(s.running.is_some());
    typed(&mut s, &["10,0", "", "foo", "1e400,0"]);
    s.cancel();
    assert!(s.running.is_none());
    let (p, q) = ends(&s, a);
    assert!(p.is_finite() && q.is_finite());
}

// ---------------- multifunctional grips ----------------

fn pline(s: &mut Session, pts: &[[f64; 2]], closed: bool) -> Handle {
    s.execute("pline", &json!({ "vertices": pts, "closed": closed })).unwrap();
    s.doc().unwrap().model.iter().last().unwrap().handle
}

fn vertices(s: &Session, h: Handle) -> Vec<(Vec2, f64)> {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::LwPolyline(p) => p.vertices.iter().map(|v| (v.p, v.bulge)).collect(),
        k => panic!("not a polyline: {k:?}"),
    }
}

#[test]
fn polyline_vertex_options() {
    let mut s = Session::new();
    let h = pline(&mut s, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], false);
    s.set_selection(vec![h]);
    let undo = s.state().unwrap().undo.len();
    s.start_grip_edit(&[(h, grip_index(&s, h, 10.0, 0.0))]).unwrap();
    assert!(s.prompt_text().contains("[Base point/Copy/Undo/Add vertex/Remove vertex/eXit]"), "{}", s.prompt_text());
    // Add vertex after the hot vertex.
    typed(&mut s, &["A"]);
    assert!(s.prompt_text().contains("** ADD VERTEX ** Specify new vertex point"), "{}", s.prompt_text());
    typed(&mut s, &["15,5"]);
    assert!(s.running.is_none());
    let v: Vec<Vec2> = vertices(&s, h).into_iter().map(|v| v.0).collect();
    assert_eq!(v.len(), 4);
    assert!(near(v[2], 15.0, 5.0), "{v:?}");
    assert_eq!(s.state().unwrap().undo.len(), undo + 1);

    // Remove vertex acts at once.
    s.start_grip_edit(&[(h, grip_index(&s, h, 15.0, 5.0))]).unwrap();
    typed(&mut s, &["R"]);
    assert!(s.running.is_none());
    assert_eq!(vertices(&s, h).len(), 3);

    // Add vertex from a segment midpoint: the new vertex goes on that segment.
    s.start_grip_edit(&[(h, grip_index(&s, h, 5.0, 0.0))]).unwrap();
    typed(&mut s, &["A", "5,-3"]);
    let v: Vec<Vec2> = vertices(&s, h).into_iter().map(|v| v.0).collect();
    assert!(v.len() == 4 && near(v[1], 5.0, -3.0), "{v:?}");

    // Enter at an option prompt goes back to STRETCH.
    s.start_grip_edit(&[(h, 0)]).unwrap();
    typed(&mut s, &["A", ""]);
    assert!(s.prompt_text().contains("** STRETCH **"), "{}", s.prompt_text());
    typed(&mut s, &["X"]);
    assert_eq!(vertices(&s, h).len(), 4);
}

#[test]
fn polyline_segment_converts_to_arc_and_back() {
    let mut s = Session::new();
    let h = pline(&mut s, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], false);
    s.set_selection(vec![h]);
    let mid = grip_index(&s, h, 5.0, 0.0);
    s.start_grip_edit(&[(h, mid)]).unwrap();
    assert!(s.prompt_text().contains("Add vertex/conVert to arc/eXit"), "{}", s.prompt_text());
    typed(&mut s, &["V", "5,3"]);
    let b = vertices(&s, h)[0].1;
    assert!(b.abs() > 0.1, "an arc segment: bulge {b}");
    // The arc's midpoint grip now offers Convert to Line.
    let g = s.grips_of(h).unwrap();
    assert!(near(g[mid], 5.0, 3.0), "{g:?}");
    s.start_grip_edit(&[(h, mid)]).unwrap();
    assert!(s.prompt_text().contains("conVert to line"), "{}", s.prompt_text());
    typed(&mut s, &["V"]);
    assert!(s.running.is_none());
    assert_eq!(vertices(&s, h)[0].1, 0.0);
}

#[test]
fn line_and_arc_lengthen_and_radius() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.set_selection(vec![a]);
    s.start_grip_edit(&[(a, 2)]).unwrap();
    assert!(s.prompt_text().contains("Undo/Lengthen/eXit"), "{}", s.prompt_text());
    // A picked point is projected onto the line.
    typed(&mut s, &["L", "15,3"]);
    assert!(near(ends(&s, a).1, 15.0, 0.0), "{:?}", ends(&s, a));
    // A typed value is the change in length; from the start grip.
    s.start_grip_edit(&[(a, 0)]).unwrap();
    typed(&mut s, &["L", "-5"]);
    assert!(near(ends(&s, a).0, 5.0, 0.0), "{:?}", ends(&s, a));
    // Shortening past the other end is refused (re-prompts).
    s.start_grip_edit(&[(a, 2)]).unwrap();
    typed(&mut s, &["L", "-50"]);
    assert!(s.running.is_some());
    s.cancel();
    assert!(near(ends(&s, a).1, 15.0, 0.0));

    // Arc: Radius from the midpoint grip, Lengthen from an end grip.
    s.execute("arc", &json!({ "center": [0, 0], "radius": 5, "start": 0, "end": 90 })).unwrap();
    let arc = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.set_selection(vec![arc]);
    s.start_grip_edit(&[(arc, 1)]).unwrap();
    assert!(s.prompt_text().contains("Undo/Radius/eXit"), "{}", s.prompt_text());
    typed(&mut s, &["R", "8"]);
    s.start_grip_edit(&[(arc, 2)]).unwrap();
    typed(&mut s, &["L", "-1,0.0001"]);
    match &s.doc().unwrap().entity(arc).unwrap().kind {
        EntityKind::Arc(k) => {
            assert!((k.radius - 8.0).abs() < 1e-9, "{k:?}");
            assert!((k.end.to_degrees() - 180.0).abs() < 0.01, "{k:?}");
        }
        k => panic!("{k:?}"),
    }
}

#[test]
fn lengthen_from_a_grip_follows_a_sloped_line() {
    // (0, 0, 0) to (3, 0, 4): 5 long, 3 of it in plan (#4484).
    let sloped = |to_x: f64| {
        let mut s = Session::new();
        let h = line(&mut s, [0.0, 0.0], [3.0, 0.0]);
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Line(l) = &mut e.kind {
                    l.b.x = to_x;
                    l.b.z = 4.0;
                }
            })
            .unwrap();
        s.set_selection(vec![h]);
        (s, h)
    };
    let check = |s: &Session, h: Handle, a: [f64; 3], b: [f64; 3]| match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Line(l) => {
            for (got, want) in [(l.a, a), (l.b, b)] {
                assert!((got - Vec3::new(want[0], want[1], want[2])).len() < 1e-9, "{l:?}");
            }
        }
        k => panic!("not a line: {k:?}"),
    };
    // A typed change in length, from either end.
    let (mut s, h) = sloped(3.0);
    s.start_grip_edit(&[(h, 2)]).unwrap();
    typed(&mut s, &["L", "5"]);
    check(&s, h, [0.0, 0.0, 0.0], [6.0, 0.0, 8.0]);
    s.start_grip_edit(&[(h, 0)]).unwrap();
    typed(&mut s, &["L", "5"]);
    check(&s, h, [-3.0, 0.0, -4.0], [6.0, 0.0, 8.0]);
    // A picked point is in plan, so the end goes above it.
    let (mut s, h) = sloped(3.0);
    s.start_grip_edit(&[(h, 2)]).unwrap();
    typed(&mut s, &["L", "6,1"]);
    check(&s, h, [0.0, 0.0, 0.0], [6.0, 0.0, 8.0]);
    // A vertical line takes a length, but no point.
    let (mut s, h) = sloped(0.0);
    let p = |k: &str, v: serde_json::Value| json!({ "handle": h.hex(), "index": 2, "option": "lengthen", k: v });
    let e = s.execute("grip.option", &p("to", json!([5, 0]))).unwrap_err().to_string();
    assert!(e.contains("give a length instead of a point"), "{e}");
    // The middle grip has no Lengthen, by a length either.
    let e = s.execute("grip.option", &json!({ "handle": h.hex(), "index": 1, "option": "lengthen", "to": [5, 0] })).unwrap_err().to_string();
    assert!(e.contains("doesn't apply"), "{e}");
    s.start_grip_edit(&[(h, 2)]).unwrap();
    s.cmdline("L").unwrap();
    let _ = s.cmdline("5,0");
    assert!(s.log.iter().any(|l| l.contains("give a length instead of a point")), "{:?}", s.log);
    s.cancel();
    check(&s, h, [0.0, 0.0, 0.0], [0.0, 0.0, 4.0]);
    s.execute("grip.option", &p("value", json!(2))).unwrap();
    check(&s, h, [0.0, 0.0, 0.0], [0.0, 0.0, 6.0]);
}

#[test]
fn grip_option_json_form() {
    let mut s = Session::new();
    let h = pline(&mut s, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], false);
    s.execute("grip.option", &json!({ "handle": h.hex(), "index": 0, "option": "addVertex", "to": [-5, 0] })).unwrap();
    assert_eq!(vertices(&s, h).len(), 4);
    s.execute("grip.option", &json!({ "handle": h.hex(), "index": 0, "option": "removeVertex" })).unwrap();
    assert_eq!(vertices(&s, h).len(), 3);
    // Options that don't apply, unknown options and hostile values are errors, not panics.
    for p in [
        json!({ "handle": h.hex(), "index": 0, "option": "radius", "value": 3 }),
        json!({ "handle": h.hex(), "index": 0, "option": "explode" }),
        json!({ "handle": h.hex(), "index": 99, "option": "addVertex", "to": [1, 1] }),
        json!({ "handle": h.hex(), "index": 1, "option": "toArc", "to": [1e308, 1e308] }),
        json!({ "handle": h.hex(), "index": 1, "option": "toArc" }),
        json!({ "index": 1, "option": "toLine" }),
    ] {
        assert!(s.execute("grip.option", &p).is_err(), "{p}");
    }
}

#[test]
fn a_scale_copy_whose_measurement_overflows_is_refused_before_it_is_added() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [100.0, 0.0]);
    // 100 long is still finite with this factor, 200 long is not.
    s.execute("setvar", &json!({"name":"DIMLFAC", "value":1.5e306})).unwrap();
    let r = s.execute("dimlinear", &json!({"p1":[0,0], "p2":[100,0], "at":[50,15]})).unwrap();
    let d = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    s.set_selection(vec![a, d]);
    let count = s.doc().unwrap().model.iter().count();
    s.start_grip_edit(&[(a, 0)]).unwrap();
    // SCALE in Copy mode, by 2: the copy is refused and nothing was ever in the drawing.
    typed(&mut s, &["", "", "", "C"]);
    assert!(s.cmdline("2").is_ok());
    assert_eq!(s.doc().unwrap().model.iter().count(), count, "no copy was added");
    assert!(s.running.is_some(), "the grip edit goes on at its prompt");
    typed(&mut s, &["X"]);
    assert!(s.running.is_none());
    assert_eq!(s.doc().unwrap().model.iter().count(), count);
}

/// A line from 0,0 to 10,0 with its end grip hot, after a point given somewhere else.
fn hot_end() -> (Session, Handle) {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.set_selection(vec![a]);
    typed(&mut s, &["ID", "50,60"]);
    s.start_grip_edit(&[(a, grip_index(&s, a, 10.0, 0.0))]).unwrap();
    (s, a)
}

#[test]
fn a_relative_point_is_measured_from_the_grip() {
    for (input, x, y) in [("@4,0", 14.0, 0.0), ("@5<90", 10.0, 5.0), ("@", 10.0, 0.0), ("4,0", 4.0, 0.0)] {
        let (mut s, a) = hot_end();
        typed(&mut s, &[input]);
        let (p, q) = ends(&s, a);
        assert!(near(p, 0.0, 0.0) && near(q, x, y), "{input}: {p:?} {q:?}");
    }
    // The other modes too: MOVE takes the whole line along.
    let (mut s, a) = hot_end();
    typed(&mut s, &["", "@4,3"]);
    let (p, q) = ends(&s, a);
    assert!(near(p, 4.0, 3.0) && near(q, 14.0, 3.0), "{p:?} {q:?}");
}

#[test]
fn relative_copies_and_a_new_base_point_are_measured_from_the_base() {
    // Each copy from the base, not from the copy before.
    let (mut s, _) = hot_end();
    typed(&mut s, &["C", "@0,5", "@0,7", ""]);
    let got: Vec<Vec2> = lines(&s).into_iter().map(|(_, b)| b).collect();
    assert!(got.len() == 3 && near(got[1], 10.0, 5.0) && near(got[2], 10.0, 7.0), "{got:?}");
    // The new base is typed relative to the grip (11,1), and what follows is relative to it.
    for to in ["15,4", "@4,3"] {
        let (mut s, a) = hot_end();
        typed(&mut s, &["B", "@1,1", to]);
        assert!(near(ends(&s, a).1, 14.0, 3.0), "{to}: {:?}", ends(&s, a));
    }
    // A Z typed with the base point stays, for the points after a copy too.
    let (mut s, _) = hot_end();
    typed(&mut s, &["B", "3,0,5", "C", "@1,0"]);
    assert_eq!(s.last_point3(), Vec3::new(3.0, 0.0, 5.0));
}

#[test]
fn a_relative_point_after_a_refused_one_or_a_reference_is_measured_from_the_base() {
    // A point in line with the segment makes no arc.
    let mut s = Session::new();
    let h = pline(&mut s, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], false);
    s.set_selection(vec![h]);
    let mid = grip_index(&s, h, 5.0, 0.0);
    s.start_grip_edit(&[(h, mid)]).unwrap();
    typed(&mut s, &["V", "8,0"]);
    assert!(s.running.is_some() && vertices(&s, h)[0].1 == 0.0, "refused: {:?}", s.log);
    typed(&mut s, &["@0,3"]);
    assert!(near(s.grips_of(h).unwrap()[mid], 5.0, 3.0), "{:?}", s.grips_of(h));
    // ROTATE, Reference: the angle between two points is 0, the new one points straight up from
    // the base, so the line hangs down from it.
    let (mut s, a) = hot_end();
    typed(&mut s, &["", "", "R", "20,20", "@5,0", "@0,5"]);
    assert!(near(ends(&s, a).0, 10.0, -10.0), "{:?}", ends(&s, a));
}

#[test]
fn a_relative_point_after_a_dropped_modifier_is_measured_from_the_base() {
    for modifier in ["FROM", "M2P"] {
        let (mut s, a) = hot_end();
        typed(&mut s, &[modifier, "20,20", "", "@4,0"]);
        assert!(near(ends(&s, a).1, 14.0, 0.0), "{modifier}: {:?}", ends(&s, a));
        // At the second reference point: from the first one, so the angle between them is 0.
        let (mut s, a) = hot_end();
        typed(&mut s, &["", "", "R", "20,20", modifier, "50,70", "", "@5,0", "@0,5"]);
        assert!(near(ends(&s, a).0, 10.0, -10.0), "{modifier}: {:?}", ends(&s, a));
    }
}

#[test]
fn a_refused_reference_or_base_point_leaves_the_last_point_as_it_was() {
    // The second reference point is the first again, only higher.
    let (mut s, _) = hot_end();
    typed(&mut s, &["", "", "R", "20,20,2", "20,20,5"]);
    assert!(s.running.is_some(), "refused: {:?}", s.log);
    assert_eq!(s.last_point3(), Vec3::new(20.0, 20.0, 2.0));

    // A base point no drawing can have, from a caller of the engine.
    let (mut s, a) = hot_end();
    typed(&mut s, &["B"]);
    let _ = s.input(cadcraft_engine::Input::Point(Vec2::new(f64::INFINITY, 0.0)));
    assert_eq!(s.last_point3(), Vec3::new(10.0, 0.0, 0.0));
    // The prompt stays, and takes a base point.
    typed(&mut s, &["0,0", "@4,0"]);
    assert!(near(ends(&s, a).1, 14.0, 0.0), "{:?}", ends(&s, a));
}

#[test]
fn a_grip_picked_in_the_typed_command_is_what_relative_points_start_from() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.set_selection(vec![a]);
    // The pick is a hair off the grip.
    typed(&mut s, &["GRIP", "10.001,0", "", "@4,0"]);
    assert!(near(ends(&s, a).1, 14.0, 0.0), "{:?}", ends(&s, a));
}

#[test]
fn relative_points_on_viewport_and_dimension_grips_start_from_the_grip() {
    // The dimension line of a linear dimension, 30 up, goes 15 further.
    let mut s = Session::new();
    let r = s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [100, 0], "at": [50, 30]})).unwrap();
    let h = Handle::parse_hex(r.get("handle").unwrap_or(&r["handles"][0]).as_str().unwrap()).unwrap();
    let grip = s.grips_of(h).unwrap().iter().position(|g| (g.y - 30.0).abs() < 1e-9).unwrap();
    typed(&mut s, &["ID", "500,600"]);
    s.start_grip_edit(&[(h, grip)]).unwrap();
    typed(&mut s, &["@0,15"]);
    assert!((s.grips_of(h).unwrap()[grip].y - 45.0).abs() < 1e-9, "{:?}", s.grips_of(h));

    // A corner of a paper space viewport.
    let mut s = Session::new();
    typed(&mut s, &["LAYOUT", "S", "Layout1"]);
    let r = s.execute("mview", &json!({ "p1": [20, 20], "p2": [120, 90] })).unwrap();
    let h = Handle::parse_hex(r["viewports"][0].as_str().unwrap()).unwrap();
    let corner = grip_index(&s, h, 120.0, 90.0);
    typed(&mut s, &["ID", "500,600"]);
    s.start_grip_edit(&[(h, corner)]).unwrap();
    typed(&mut s, &["@10,5"]);
    assert!(near(s.grips_of(h).unwrap()[corner], 130.0, 95.0), "{:?}", s.grips_of(h));
}
