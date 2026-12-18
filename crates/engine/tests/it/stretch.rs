//! STRETCH: repeated crossing selections until Enter, the `C`/`W` selection keywords, and the
//! Displacement option (typed, or Enter at the base point prompt).

use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};

/// Every line as ((ax, ay), (bx, by)), sorted by the first x.
fn lines(s: &Session) -> Vec<((f64, f64), (f64, f64))> {
    let mut v: Vec<_> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(((l.a.x, l.a.y), (l.b.x, l.b.y))) } else { None })
        .collect();
    v.sort_by(|a, b| a.0.0.total_cmp(&b.0.0).then(a.0.1.total_cmp(&b.0.1)));
    v
}

fn session_with_lines(lines: &[&str]) -> Session {
    let mut s = Session::new();
    for l in lines {
        s.cmdline(&format!("LINE {l}")).unwrap();
        s.cmdline("").unwrap();
    }
    s
}

#[test]
fn stretch_script_with_crossing_keyword() {
    let mut s = session_with_lines(&["0,0 10,0"]);
    s.script("STRETCH C 12,1 8,-1  0,0 5,0\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(lines(&s), vec![((0.0, 0.0), (15.0, 0.0))]);
}

#[test]
fn stretch_keeps_selecting_until_enter() {
    let mut s = session_with_lines(&["0,0 10,0", "0,5 10,5"]);
    // Two implied crossing windows (right to left), each around one right-hand end.
    s.cmdline("STRETCH").unwrap();
    for t in ["12,1", "8,-1", "12,6", "8,4", ""] {
        s.cmdline(t).unwrap();
    }
    assert!(s.prompt_text().contains("base point"), "{}", s.prompt_text());
    s.cmdline("0,0").unwrap();
    s.cmdline("0,2").unwrap();
    assert!(s.running.is_none());
    assert_eq!(lines(&s), vec![((0.0, 0.0), (10.0, 2.0)), ((0.0, 5.0), (10.0, 7.0))]);
}

#[test]
fn stretch_displacement_option() {
    // Enter at the base point prompt asks for a displacement.
    let mut s = session_with_lines(&["0,0 10,0"]);
    s.script("STRETCH C 12,1 8,-1\n\n\n3,4\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(lines(&s), vec![((0.0, 0.0), (13.0, 4.0))]);
    // The Displacement keyword does the same.
    let mut s = session_with_lines(&["0,0 10,0"]);
    s.script("STRETCH C 12,1 8,-1  D 3,4\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(lines(&s), vec![((0.0, 0.0), (13.0, 4.0))]);
    // Enter at the second point uses the base point as the displacement.
    let mut s = session_with_lines(&["0,0 10,0"]);
    s.script("STRETCH C 12,1 8,-1  2,0\n\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(lines(&s), vec![((0.0, 0.0), (12.0, 0.0))]);
}

#[test]
fn stretch_shift_click_removes_without_changing_add_mode() {
    let mut session = session_with_lines(&["0,0 10,0", "0,5 10,5"]);
    session.cmdline("STRETCH C 12,6 8,-1").unwrap();
    assert_eq!(session.selection().len(), 2);
    session.input_with_shift(Input::Point(Vec2::new(10.0, 0.0)), true).unwrap();
    assert_eq!(session.selection().len(), 1);
    session.input_with_shift(Input::Point(Vec2::new(5.0, 20.0)), true).unwrap();
    session.input_with_shift(Input::Point(Vec2::new(5.0, 21.0)), true).unwrap();
    assert_eq!(session.selection().len(), 1);
    session.input_with_shift(Input::Point(Vec2::new(10.0, 0.0)), false).unwrap();
    assert_eq!(session.selection().len(), 2);
    session.input_with_shift(Input::Point(Vec2::new(10.0, 0.0)), true).unwrap();
    session.script("\n0,0\n0,2\n").unwrap();
    assert!(session.running.is_none());
    assert_eq!(lines(&session), vec![((0.0, 0.0), (10.0, 0.0)), ((0.0, 5.0), (10.0, 7.0))]);
}

#[test]
fn stretch_shift_window_removes_in_both_directions() {
    for (first, second) in [(Vec2::new(12.0, 1.0), Vec2::new(-2.0, -1.0)), (Vec2::new(-2.0, -1.0), Vec2::new(12.0, 1.0))] {
        let mut session = session_with_lines(&["0,0 10,0", "0,5 10,5"]);
        session.cmdline("STRETCH C 12,6 8,-1").unwrap();
        assert_eq!(session.selection().len(), 2);
        session.input_with_shift(Input::Point(first), true).unwrap();
        session.input_with_shift(Input::Point(second), true).unwrap();
        assert_eq!(session.selection().len(), 1);
        session.script("\n0,0\n0,2\n").unwrap();
        assert!(session.running.is_none());
        assert_eq!(lines(&session), vec![((0.0, 0.0), (10.0, 0.0)), ((0.0, 5.0), (10.0, 7.0))]);
    }
}

#[test]
fn stretch_window_uses_shift_at_the_second_corner() {
    for (first_shift, second_shift, expected) in [(true, false, 2), (false, true, 1)] {
        let mut session = session_with_lines(&["0,0 10,0", "0,5 10,5"]);
        session.cmdline("STRETCH C 12,6 8,-1").unwrap();
        session.input_with_shift(Input::Point(Vec2::new(12.0, 1.0)), first_shift).unwrap();
        session.input_with_shift(Input::Point(Vec2::new(8.0, -1.0)), second_shift).unwrap();
        assert_eq!(session.selection().len(), expected, "first shift {first_shift}, second shift {second_shift}");
    }
}

#[test]
fn stretch_window_corner_keeps_shift_through_point_modifiers() {
    for (modifier, shift, expected) in [("m2p", true, 1), ("m2p", false, 2), ("non", true, 1), ("end", true, 1)] {
        let mut session = session_with_lines(&["0,0 10,0", "0,5 10,5"]);
        session.cmdline("STRETCH C 12,6 8,-1").unwrap();
        session.input(Input::Point(Vec2::new(12.0, 1.0))).unwrap();
        session.cmdline(modifier).unwrap();
        if modifier == "m2p" {
            session.input(Input::Point(Vec2::new(6.0, -1.0))).unwrap();
            session.input_with_shift(Input::Point(Vec2::new(10.0, -1.0)), shift).unwrap();
        } else if modifier == "non" {
            session.input_with_shift(Input::Point(Vec2::new(8.0, -1.0)), shift).unwrap();
        } else {
            session.input_with_shift(Input::Point(Vec2::new(10.0, 0.0)), shift).unwrap();
        }
        assert_eq!(session.selection().len(), expected, "modifier {modifier}, shift {shift}");
    }
}
