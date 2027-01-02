//! Options listed at the dimension and multileader prompts take effect (#243).

use cadcraft_engine::doc::{DimKind, Dimension, EntityKind, MLeader};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};

fn last(s: &Session) -> EntityKind {
    s.doc().unwrap().model.last().unwrap().kind.clone()
}

fn last_dim(s: &Session) -> Dimension {
    match last(s) {
        EntityKind::Dimension(d) => d,
        other => panic!("not a dimension: {other:?}"),
    }
}

fn last_mleader(s: &Session) -> MLeader {
    match last(s) {
        EntityKind::MLeader(m) => m,
        other => panic!("not a multileader: {other:?}"),
    }
}

fn value(s: &Session, d: &Dimension) -> String {
    cadcraft_engine::render::dimension_in(s.doc().unwrap(), d).value
}

fn near(a: Vec2, b: Vec2) -> bool {
    a.dist(b) < 1e-6
}

#[test]
fn dimlinear_angle_rotates_the_text_and_text_replaces_it() {
    let mut s = Session::new();
    s.script("dimlinear 0,0 10,0 a 30 t\nX=<>\n5,-3\n").unwrap();
    let d = last_dim(&s);
    assert_eq!(d.kind, DimKind::Linear { rotation: 0.0 }, "Angle must not rotate the dimension line");
    assert!((d.text_rotation - 30f64.to_radians()).abs() < 1e-9, "{}", d.text_rotation);
    assert_eq!(d.text, "X=<>");
    assert!(s.running.is_none());
}

#[test]
fn dimlinear_vertical_forces_the_orientation() {
    let mut s = Session::new();
    s.script("dimlinear 0,0 10,5 v").unwrap();
    let p = s.prompt_text();
    assert!(p.contains("[Mtext/Text/Angle]"), "{p}");
    s.script("5,-3\n").unwrap();
    assert_eq!(last_dim(&s).kind, DimKind::Linear { rotation: std::f64::consts::FRAC_PI_2 });
}

#[test]
fn dimordinate_datum_and_text_options() {
    let mut s = Session::new();
    // The leader endpoint alone would make a Y datum; Xdatum forces X, and Text is a text option.
    s.script("dimordinate 0,0 x t\nA <>\n10,2\n").unwrap();
    let d = last_dim(&s);
    assert_eq!(d.kind, DimKind::Ordinate { x_type: true, rotation: 0.0 });
    assert_eq!(d.text, "A <>");
    // A plain call made one dimension and ended: the next line starts a command of its own.
    assert!(s.running.is_none());
    s.script("dimordinate 0,0 y a 90 2,10\n").unwrap();
    let d = last_dim(&s);
    assert_eq!(d.kind, DimKind::Ordinate { x_type: false, rotation: 0.0 });
    assert!((d.text_rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
}

fn dimension_count(s: &Session) -> usize {
    s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Dimension(_))).count()
}

#[test]
fn a_plain_dimordinate_makes_one_dimension_and_the_next_command_runs() {
    let mut s = Session::new();
    // A script written for one dimension per call: what follows is the next command, not another feature.
    // (LINE goes on for more points until Enter, so the script ends it.)
    s.script("dimordinate 0,0 2,5\nline 0,0 10,10\n\n").unwrap();
    assert_eq!(dimension_count(&s), 1, "the line's points did not become a dimension");
    let lines = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count();
    assert_eq!(lines, 1, "the next command was run");
    assert!(s.running.is_none());
}

#[test]
fn dimordinate_with_an_origin_goes_on_to_the_next_feature_until_enter() {
    let mut s = Session::new();
    s.script("dimordinate o 0,0 2,5 2,8\n").unwrap();
    assert_eq!(dimension_count(&s), 1);
    assert!(s.running.is_some(), "the command waits for the next feature");
    // Neither the datum nor the text of the first dimension carries over to the next one.
    s.script("10,0 12,5\n").unwrap();
    assert_eq!(dimension_count(&s), 2);
    assert!(s.running.is_some());
    s.script("\n").unwrap();
    assert!(s.running.is_none(), "Enter at the feature prompt ends the command");
    assert_eq!(dimension_count(&s), 2, "ending the command keeps what it made");
}

#[test]
fn dimordinate_measures_from_the_ucs_origin_through_the_prompts_and_a_given_origin_wins() {
    use serde_json::json;
    let mut s = Session::new();
    s.execute("dimordinate", &json!({ "feature": [103, 58], "leader": [103, 70] })).unwrap();
    assert_eq!(last_dim(&s).defpt.xy(), Vec2::ZERO, "the World UCS: from 0,0");
    s.execute("ucs", &json!({ "option": "origin", "origin": [100, 50] })).unwrap();
    s.execute("dimordinate", &json!({ "feature": [103, 58], "leader": [103, 70] })).unwrap();
    assert_eq!(last_dim(&s).defpt.xy(), Vec2::ZERO, "the JSON form takes world coordinates: from 0,0 whatever the UCS");
    s.execute("dimordinate", &json!({ "feature": [103, 58], "leader": [103, 70], "origin": [90, 40] })).unwrap();
    assert_eq!(last_dim(&s).defpt.xy(), Vec2::new(90.0, 40.0), "an origin in the call is used as given");
    // Through the prompts, the same: the origin of the UCS (typed points are in the UCS).
    s.script("dimordinate 103,58 103,70\n").unwrap();
    assert_eq!(last_dim(&s).defpt.xy(), Vec2::new(100.0, 50.0), "the origin of the UCS");
}

#[test]
fn dimradius_text_options() {
    let mut s = Session::new();
    s.script("circle 0,0 5\ndimradius 5,0 t\nR=<>\na 45 8,8\n").unwrap();
    let d = last_dim(&s);
    assert_eq!(d.kind, DimKind::Radius);
    assert_eq!(d.text, "R=<>");
    assert!((d.text_rotation - 45f64.to_radians()).abs() < 1e-9);
}

#[test]
fn dimangular_quadrant_locks_the_measured_angle() {
    let mut s = Session::new();
    // Placed at (-3,-4) the arc would measure the 270° side; the quadrant keeps the 90° one.
    s.script("dimangular\n\n0,0 10,0 0,10 q 5,5 -3,-4\n").unwrap();
    let d = last_dim(&s);
    assert_eq!(value(&s, &d), "90°");
    assert!(near(d.defpt.xy(), Vec2::new(5.0, 5.0).normalized() * 5.0), "{:?}", d.defpt);
}

#[test]
fn dimarc_partial_measures_part_of_the_arc() {
    let mut s = Session::new();
    s.script("arc c 0,0 -10,0 10,0\n").unwrap();
    assert!(matches!(last(&s), EntityKind::Arc(_)), "{:?}", last(&s));
    s.script("dimarc 0,-10 p 10,0 0,-10 5,-12\n").unwrap();
    let d = last_dim(&s);
    assert_eq!(d.kind, DimKind::ArcLength);
    assert!(near(d.p13.xy(), Vec2::new(0.0, -10.0)) && near(d.p14.xy(), Vec2::new(10.0, 0.0)), "{d:?}");
    assert_eq!(value(&s, &d), "⌒15.7080");
}

#[test]
fn mleader_landing_first_and_content_first() {
    let mut s = Session::new();
    s.script("mleader l 10,5 0,0 note\n").unwrap();
    let m = last_mleader(&s);
    assert_eq!(m.leaders.len(), 1);
    assert!(near(m.leaders[0][0].xy(), Vec2::ZERO) && near(m.landing.xy(), Vec2::new(10.0, 5.0)), "{m:?}");
    assert_eq!(m.text.unwrap().contents, "note");

    s.script("mleader c 10,5 hello\n0,0\n").unwrap();
    let m = last_mleader(&s);
    assert!(near(m.leaders[0][0].xy(), Vec2::ZERO) && near(m.landing.xy(), Vec2::new(10.0, 5.0)), "{m:?}");
    assert_eq!(m.text.unwrap().contents, "hello");
}

#[test]
fn mleader_options_take_effect() {
    let mut s = Session::new();
    // Enter opens Options; Maxpoints 3 and no landing line.
    s.script("mleader\n\nm 3 a n x 0,0 5,5 10,5 txt\n").unwrap();
    let m = last_mleader(&s);
    assert_eq!(m.leaders[0].len(), 2, "{m:?}");
    assert!(near(m.leaders[0][1].xy(), Vec2::new(5.0, 5.0)) && near(m.landing.xy(), Vec2::new(10.0, 5.0)));
    assert_eq!(m.dogleg, 0.0);
    assert_eq!(m.text.unwrap().contents, "txt");

    // First angle constraint snaps the leader to 45° steps (a new session: MLEADER would keep the
    // Maxpoints and landing chosen above).
    let mut s = Session::new();
    s.script("mleader o f 45 x 0,0 10,8 note\n").unwrap();
    let m = last_mleader(&s);
    let r = Vec2::new(10.0, 8.0).len();
    assert!(near(m.landing.xy(), Vec2::new(r, r) / 2f64.sqrt()), "{:?}", m.landing);

    // A constrained point is the base of the next relative one: `@10,0` from (0,5), where the
    // second point went, not from (3,4), where it was typed.
    let mut t = Session::new();
    t.script("mleader o m 3 f 90 x 0,0 3,4 @10,0 note\n").unwrap();
    let m = last_mleader(&t);
    assert!(near(m.leaders[0][1].xy(), Vec2::new(0.0, 5.0)), "{m:?}");
    assert!(near(m.landing.xy(), Vec2::new(10.0, 5.0)), "{:?}", m.landing);

    // Leader type sPline keeps the following input and draws a spline leader.
    s.script("mleader o l p x 0,0 4,4 hi\n").unwrap();
    let m = last_mleader(&s);
    assert!(m.spline);
    assert_eq!(m.text.unwrap().contents, "hi");
    assert!(s.running.is_none());
}

#[test]
fn dimordinate_origin_and_select_set_where_the_values_start() {
    let mut s = Session::new();
    // Origin: set once, it holds for every dimension of the command, whatever the UCS is.
    s.script("dimordinate o 5,7 8,9 8,20\n").unwrap();
    let first = s.doc().unwrap().model.last().unwrap().handle;
    assert_eq!(last_dim(&s).defpt.xy(), Vec2::new(5.0, 7.0));
    s.script("20,9 20,30\n").unwrap();
    assert_eq!(last_dim(&s).defpt.xy(), Vec2::new(5.0, 7.0), "the next feature measures from the same origin");
    s.script("\n").unwrap();
    assert!(s.running.is_none());

    // A new command starts over from its first feature; Select takes the origin of a dimension drawn.
    s.script("dimordinate 1,1 1,5\n").unwrap();
    assert_eq!(last_dim(&s).defpt.xy(), Vec2::ZERO, "a command of its own starts from the UCS origin again");
    assert!(s.running.is_none());
    s.script("dimordinate s\n").unwrap();
    s.input(Input::Pick(vec![first])).unwrap();
    s.script("30,0 30,10\n").unwrap();
    assert_eq!(last_dim(&s).defpt.xy(), Vec2::new(5.0, 7.0), "the origin of the dimension that was selected");
    s.script("\n").unwrap();
    assert!(s.running.is_none());
}

#[test]
fn dimordinate_select_refuses_an_object_that_is_not_an_ordinate_dimension() {
    let mut s = Session::new();
    s.script("line 0,0 10,0\n\n").unwrap();
    let line = s.doc().unwrap().model.last().unwrap().handle;
    s.script("dimordinate s\n").unwrap();
    s.input(Input::Pick(vec![line])).unwrap();
    assert!(s.prompt_text().contains("Select an ordinate dimension"), "{}", s.prompt_text());
    // Enter gives up the selection and the feature prompt returns, with the origin unchanged.
    s.script("\n").unwrap();
    s.script("3,3 3,9\n").unwrap();
    assert_eq!(last_dim(&s).defpt.xy(), Vec2::ZERO, "no origin was taken from the line");
}

#[test]
fn dimordinate_row_holds_its_undo_step_until_enter() {
    let line = serde_json::json!({ "points": [[0, 0], [10, 0]] });
    let mut s = Session::new();
    // A plain call ends at once and leaves the drawing free.
    s.script("dimordinate 1,1 1,5\n").unwrap();
    s.execute("line", &line).unwrap();

    // With an origin chosen the row is one undo step: no other edit or undo slips in before Enter.
    s.script("dimordinate o 5,7 8,9 8,20\n").unwrap();
    assert!(s.running.is_some());
    assert!(s.execute("line", &line).is_err());
    assert!(s.undo().is_err());
    s.script("\n").unwrap();
    assert!(s.running.is_none());
    s.execute("line", &line).unwrap();
}

#[test]
fn dimordinate_select_left_with_enter_drops_the_selection_corner_a_miss_left() {
    let mut s = Session::new();
    s.script("dimordinate s\n").unwrap();
    // A click on empty space only opens a selection window.
    s.input(Input::Point(Vec2::new(500.0, 500.0))).unwrap();
    assert!(s.pending_window.is_some());
    s.script("\n").unwrap();
    assert!(s.pending_window.is_none(), "Enter gives up the selection and its corner with it");
    // Select again: the next click starts a new window instead of closing the old one.
    s.script("s\n").unwrap();
    s.input(Input::Point(Vec2::new(600.0, 600.0))).unwrap();
    assert_eq!(s.pending_window.as_ref().map(|w| w.corner), Some(Vec2::new(600.0, 600.0)));
}

#[test]
fn dimordinate_select_succeeding_by_a_word_drops_the_selection_corner_a_miss_left() {
    let mut s = Session::new();
    s.script("dimordinate o 0,0 10,10 10,20\n\n").unwrap();
    s.script("dimordinate s\n").unwrap();
    s.input(Input::Point(Vec2::new(500.0, 500.0))).unwrap();
    assert!(s.pending_window.is_some());
    // Last selects the dimension without using the corner.
    s.script("last\n").unwrap();
    assert!(s.pending_window.is_none(), "{}", s.prompt_text());
    assert!(s.prompt_text().contains("feature"), "{}", s.prompt_text());
}

#[test]
fn dimordinate_zero_after_select_leaves_the_type_to_the_leader_of_the_first_dimension() {
    let mut s = Session::new();
    s.script("dimordinate o 0,0 10,10 10,20\n\n").unwrap();
    assert_eq!(last_dim(&s).kind, DimKind::Ordinate { x_type: true, rotation: 0.0 });
    let picked = s.doc().unwrap().model.last().unwrap().handle;
    s.script("dimordinate s\n").unwrap();
    s.input(Input::Pick(vec![picked])).unwrap();
    // A sideways leader reads Y on its own; the type of the picked dimension no longer holds.
    s.script("z 14,13 25,14\n").unwrap();
    assert_eq!(last_dim(&s).kind, DimKind::Ordinate { x_type: false, rotation: 0.0 });
}

#[test]
fn dimordinate_json_refuses_a_malformed_origin_and_defaults_only_when_it_is_absent() {
    let mut s = Session::new();
    let at = |origin: serde_json::Value| serde_json::json!({ "feature": [5, 5], "leader": [5, 8], "origin": origin });
    for bad in [serde_json::json!([5]), serde_json::json!({ "x": 5 }), serde_json::json!("nope"), serde_json::json!(7)] {
        assert!(s.execute("dimordinate", &at(bad.clone())).is_err(), "{bad}");
    }
    assert!(s.doc().unwrap().model.is_empty());
    s.execute("dimordinate", &at(serde_json::Value::Null)).unwrap();
    assert_eq!(last_dim(&s).defpt.xy(), Vec2::ZERO);
    s.execute("dimordinate", &at(serde_json::json!([2, 3]))).unwrap();
    assert_eq!(last_dim(&s).defpt.xy(), Vec2::new(2.0, 3.0));
}

#[test]
fn dimordinate_zero_makes_the_first_feature_the_origin_and_the_next_ones_measure_from_it() {
    let mut s = Session::new();
    s.script("dimordinate z 10,10 10,20\n").unwrap();
    let first = last_dim(&s);
    assert_eq!(first.defpt.xy(), first.p13.xy(), "the first dimension sits on its own origin: it reads 0");
    s.script("14,13 14,25\n").unwrap();
    let second = last_dim(&s);
    assert_eq!(second.defpt.xy(), first.defpt.xy(), "the next one measures from the first");
    assert_ne!(second.p13.xy(), second.defpt.xy());
}

#[test]
fn dimordinate_zero_replaces_an_origin_chosen_before_it() {
    let mut s = Session::new();
    s.script("dimordinate o 5,7 z 10,10 10,20\n").unwrap();
    let first = last_dim(&s);
    assert_eq!(first.defpt.xy(), first.p13.xy(), "Zero after Origin: the feature is the origin, it reads 0");
    s.script("14,13 14,25\n").unwrap();
    assert_eq!(last_dim(&s).defpt.xy(), first.defpt.xy(), "the next one measures from the feature, not from the old origin");
}

#[test]
fn dimordinate_next_dimensions_run_the_same_way_as_the_one_that_marks_the_zero() {
    let mut s = Session::new();
    s.script("dimordinate o 0,0 10,10 10,20\n").unwrap();
    assert_eq!(last_dim(&s).kind, DimKind::Ordinate { x_type: true, rotation: 0.0 });
    // A leader pointed sideways would make a Y dimension on its own; the next ones follow the first.
    s.script("14,13 25,14\n").unwrap();
    assert_eq!(last_dim(&s).kind, DimKind::Ordinate { x_type: true, rotation: 0.0 });
    // Ydatum asked for a dimension is used, and the ones after it follow that one.
    s.script("18,15 y 18,25\n").unwrap();
    assert_eq!(last_dim(&s).kind, DimKind::Ordinate { x_type: false, rotation: 0.0 });
    s.script("20,16 20,30\n").unwrap();
    assert_eq!(last_dim(&s).kind, DimKind::Ordinate { x_type: false, rotation: 0.0 });
}
