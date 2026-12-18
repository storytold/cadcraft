//! SCALE's reLative option (#3788): for that run, a dragged, picked or typed point's factor is
//! measured against the selection: the point's distance from the base point over the distance from
//! the base point to the farthest corner of the selection's extents, so that corner gives 1 in any
//! units and at any size. The preview and the scaled result agree; typed factors, Copy, Reference
//! and the factor offered next time work as before. Without the option a point's factor is its
//! distance from the base point, as before.

use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};

/// A session with an open `w` x `h` frame of two lines, (0,0)-(w,0) and (w,0)-(w,h).
fn frame(w: f64, h: f64) -> Session {
    let mut s = Session::new();
    s.cmdline(&format!("LINE 0,0 {w},0 {w},{h}")).unwrap();
    s.cmdline("").unwrap();
    s
}

/// SCALE of everything, at "Specify scale factor" with the base point at `base`, without reLative.
fn at_plain_factor(s: &mut Session, base: &str) {
    for line in ["SCALE", "ALL", "", base] {
        s.cmdline(line).unwrap();
    }
}

/// As [`at_plain_factor`], with reLative chosen (its shortcut, `L`).
fn at_factor(s: &mut Session, base: &str) {
    at_plain_factor(s, base);
    s.cmdline("L").unwrap();
}

/// The lines' lengths, in drawing order.
fn lengths(s: &Session) -> Vec<f64> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.a.xy().dist(l.b.xy())) } else { None }).collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9 * b.abs().max(1.0)
}

/// The scale the preview is drawn at with the cursor at `c`.
fn drag_scale(s: &Session, c: Vec2) -> f64 {
    s.drag(c).unwrap().0.matrix.scale_factor()
}

#[test]
fn without_the_option_a_picked_or_typed_point_gives_its_distance_from_the_base_point() {
    // A pick and the same point typed at the factor prompt: both scale by the point's distance
    // from the base point, as before #3788, and no circle is offered.
    let mut s = frame(2000.0, 1000.0);
    at_plain_factor(&mut s, "0,0");
    assert_eq!(s.current_prompt().unwrap().factor_unit, None);
    assert!(near(s.live_factor(Vec2::new(0.0, 2.0)).unwrap(), 2.0));
    assert!(near(drag_scale(&s, Vec2::new(0.0, 2.0)), 2.0));
    s.input(Input::Point(Vec2::new(0.0, 2.0))).unwrap();
    assert!(s.running.is_none(), "{:?}", s.log);
    let picked = lengths(&s);
    let mut s = frame(2000.0, 1000.0);
    at_plain_factor(&mut s, "0,0");
    s.cmdline("0,2").unwrap();
    assert!(s.running.is_none(), "{:?}", s.log);
    assert_eq!(lengths(&s), picked);
    assert!(near(picked[0], 2.0 * 2000.0) && near(picked[1], 2.0 * 1000.0), "{picked:?}");
}

#[test]
fn with_the_option_a_picked_or_typed_point_is_measured_against_the_selection() {
    // Twice the farthest corner's distance, picked or typed: a factor of 2, not the 4472 its
    // distance from the base point would give.
    let corner = Vec2::new(2000.0, 1000.0);
    for typed in [false, true] {
        let mut s = frame(2000.0, 1000.0);
        at_factor(&mut s, "0,0");
        if typed {
            s.cmdline("4000,2000").unwrap();
        } else {
            s.input(Input::Point(corner * 2.0)).unwrap();
        }
        assert!(s.running.is_none(), "typed {typed}: {:?}", s.log);
        let got = lengths(&s);
        assert!(near(got[0], 2.0 * 2000.0) && near(got[1], 2.0 * 1000.0), "typed {typed}: {got:?}");
    }
}

#[test]
fn the_option_lasts_for_one_run() {
    let mut s = frame(2000.0, 1000.0);
    at_factor(&mut s, "0,0");
    assert!(s.current_prompt().unwrap().factor_unit.is_some());
    s.cmdline("4000,2000").unwrap();
    // The next SCALE measures a point from the base point again, and offers no circle.
    at_plain_factor(&mut s, "0,0");
    assert_eq!(s.current_prompt().unwrap().factor_unit, None);
    assert!(near(s.live_factor(Vec2::new(3.0, 4.0)).unwrap(), 5.0));
}

#[test]
fn the_farthest_corner_gives_one_whatever_the_size() {
    // A frame 30 m across in millimetres and one 3 units across: the same drag gives the same
    // factor.
    for size in [30000.0, 3.0] {
        let mut s = frame(size, size / 2.0);
        at_factor(&mut s, "0,0");
        let corner = Vec2::new(size, size / 2.0);
        assert!(near(s.live_factor(corner).unwrap(), 1.0), "{size}");
        assert!(near(s.live_factor(corner * 1.1).unwrap(), 1.1), "{size}");
        assert!(near(s.live_factor(corner * 0.5).unwrap(), 0.5), "{size}");
        assert!(near(drag_scale(&s, corner * 1.1), 1.1), "{size}");
        let unit = s.current_prompt().unwrap().factor_unit.unwrap();
        assert!(near(unit, corner.dist(Vec2::ZERO)), "{size}: {unit}");
    }
}

#[test]
fn the_unit_is_the_farthest_corner_from_the_base_point() {
    // Base point at the frame's centre: every corner is as far, so each gives 1.
    let mut s = frame(2000.0, 1000.0);
    at_factor(&mut s, "1000,500");
    for corner in [Vec2::new(0.0, 0.0), Vec2::new(2000.0, 1000.0), Vec2::new(0.0, 1000.0)] {
        assert!(near(s.live_factor(corner).unwrap(), 1.0), "{corner:?}");
    }
    s.cancel();
    s.set_selection(Vec::new());
    // Base point off to the left: the far right corners set the unit, the near ones give less.
    at_factor(&mut s, "-1000,0");
    let unit = Vec2::new(3000.0, 1000.0).dist(Vec2::ZERO);
    assert!(near(s.current_prompt().unwrap().factor_unit.unwrap(), unit));
    assert!(near(s.live_factor(Vec2::new(2000.0, 1000.0)).unwrap(), 1.0));
    assert!(s.live_factor(Vec2::new(0.0, 0.0)).unwrap() < 1.0);
}

#[test]
fn a_picked_point_scales_by_the_factor_the_preview_shows() {
    for (pick, c, factor) in
        [("2000,1000", Vec2::new(2000.0, 1000.0), 1.0), ("4000,2000", Vec2::new(4000.0, 2000.0), 2.0), ("500,250", Vec2::new(500.0, 250.0), 0.25)]
    {
        let mut s = frame(2000.0, 1000.0);
        at_factor(&mut s, "0,0");
        let shown = s.live_factor(c).unwrap();
        assert!(near(shown, factor), "{pick}: shown {shown}");
        assert!(near(drag_scale(&s, c), shown), "{pick}");
        s.cmdline(pick).unwrap();
        assert!(s.running.is_none(), "{pick}: {:?}", s.log);
        let got = lengths(&s);
        assert!(near(got[0], 2000.0 * factor) && near(got[1], 1000.0 * factor), "{pick}: {got:?}");
        // The next SCALE offers the factor the point gave.
        at_factor(&mut s, "0,0");
        assert!(s.prompt_text().ends_with(&format!("<{factor:.4}>:")), "{}", s.prompt_text());
    }
}

#[test]
fn typed_numbers_copy_and_reference_are_unchanged() {
    let mut s = frame(2000.0, 1000.0);
    at_factor(&mut s, "0,0");
    s.cmdline("2").unwrap();
    assert_eq!(lengths(&s), vec![4000.0, 2000.0]);
    let mut s = frame(2000.0, 1000.0);
    at_factor(&mut s, "0,0");
    s.cmdline("C").unwrap();
    s.cmdline("0.5").unwrap();
    assert_eq!(lengths(&s), vec![2000.0, 1000.0, 1000.0, 500.0]);
    // Reference: the new length is still measured from the base point, against the reference.
    let mut s = frame(2000.0, 1000.0);
    at_factor(&mut s, "0,0");
    s.cmdline("R").unwrap();
    s.cmdline("10").unwrap();
    assert!(s.current_prompt().unwrap().factor_unit.is_none());
    s.cmdline("0,30").unwrap();
    assert_eq!(lengths(&s), vec![6000.0, 3000.0]);
}

#[test]
fn copy_with_a_picked_point_scales_the_copies_by_the_factor_shown() {
    let mut s = frame(2000.0, 1000.0);
    at_factor(&mut s, "0,0");
    s.cmdline("C").unwrap();
    let c = Vec2::new(4000.0, 2000.0);
    let shown = s.live_factor(c).unwrap();
    s.cmdline("4000,2000").unwrap();
    assert!(s.running.is_none(), "{:?}", s.log);
    let got = lengths(&s);
    // The originals stay; the copies are the originals times the factor shown.
    assert_eq!(got.len(), 4, "{got:?}");
    assert!(near(got[0], 2000.0) && near(got[1], 1000.0), "{got:?}");
    assert!(near(got[2], 2000.0 * shown) && near(got[3], 1000.0 * shown), "{got:?}");
    assert!(shown > 1.5, "the far corner's double gives more than the selection: {shown}");
}

#[test]
fn a_tiny_factor_is_drawn_as_it_is_applied() {
    // A line 1e9 long: a point 0.5 from the base point gives a factor of 5e-10, which a pick
    // applies as it is, so the preview and the drag are drawn at it too.
    let mut s = Session::new();
    s.cmdline("LINE 0,0 1000000000,0").unwrap();
    s.cmdline("").unwrap();
    at_factor(&mut s, "0,0");
    let c = Vec2::new(0.5, 0.0);
    let f = s.live_factor(c).unwrap();
    assert!(f < 1e-9, "{f}");
    let drawn = drag_scale(&s, c);
    assert!((drawn / f - 1.0).abs() < 1e-9, "drag drawn at {drawn} for the factor {f}");
    // The scaled line comes first in the preview, then the rubber band.
    let scaled = s.preview(c).iter().find_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.a.xy().dist(l.b.xy())) } else { None });
    assert!(scaled.is_some_and(|l| (l - 0.5).abs() < 1e-6), "{scaled:?}");
    // On the base point, or at a point giving a factor too small to apply (1e-13), a pick is
    // refused and the preview is still drawn, shrunk almost to the base point.
    for refused in [Vec2::ZERO, Vec2::new(1e-4, 0.0)] {
        assert_eq!(s.live_factor(refused), None, "{refused:?}");
        let k = drag_scale(&s, refused);
        assert!(k.is_finite() && k > 0.0 && k < 1e-6, "{refused:?}: {k}");
    }
    // A pick there is refused and the prompt stays.
    let _ = s.cmdline("0.0001,0");
    assert!(s.running.is_some(), "the command ended: {:?}", s.log);
    s.cmdline("0.5,0").unwrap();
    assert!(s.running.is_none(), "{:?}", s.log);
    assert!((lengths(&s)[0] - 0.5).abs() < 1e-6, "{:?}", lengths(&s));
}

#[test]
fn the_unit_is_measured_to_the_extents_box_not_the_objects() {
    // A line from (-1,0) to (0,1) with the base point at the origin: both its ends are 1 away, but
    // the far corner of its extents, (-1,1), is sqrt 2 away, and that corner gives 1.
    let mut s = Session::new();
    s.cmdline("LINE -1,0 0,1").unwrap();
    s.cmdline("").unwrap();
    at_factor(&mut s, "0,0");
    let unit = s.current_prompt().unwrap().factor_unit.unwrap();
    assert!(near(unit, 2f64.sqrt()), "{unit}");
    assert!(near(s.live_factor(Vec2::new(-1.0, 1.0)).unwrap(), 1.0));
    assert!(s.live_factor(Vec2::new(0.0, 1.0)).unwrap() < 1.0);
}

#[test]
fn a_small_selection_far_from_the_origin_has_a_unit() {
    // Half a unit long, a million million units out: its far end still gives 1.
    let mut s = Session::new();
    s.cmdline("LINE 1000000000000,0 1000000000000.5,0").unwrap();
    s.cmdline("").unwrap();
    at_factor(&mut s, "1000000000000,0");
    let unit = s.current_prompt().unwrap().factor_unit;
    assert!(unit.is_some_and(|r| (r - 0.5).abs() < 1e-3), "{unit:?}");
    let f = s.live_factor(Vec2::new(1_000_000_000_001.0, 0.0)).unwrap();
    assert!((f - 2.0).abs() < 1e-3, "{f}");
}

#[test]
fn a_radius_left_by_rounding_alone_is_no_unit() {
    // A point object one unit in the last place from the base point, near the origin and far from
    // it along either axis: that distance is rounding, not a size, so there is no unit and a point
    // gives its distance from the base point.
    for (point, base, far) in [
        ("0.30000000000000004,0", "0.3,0", Vec2::new(3.3, 4.0)),
        ("1000000000000.0001,0", "1000000000000,0", Vec2::new(1_000_000_000_003.0, 4.0)),
        ("0,1000000000000.0001", "0,1000000000000", Vec2::new(3.0, 1_000_000_000_004.0)),
    ] {
        let mut s = Session::new();
        s.cmdline(&format!("POINT {point}")).unwrap();
        at_factor(&mut s, base);
        assert_eq!(s.current_prompt().unwrap().factor_unit, None, "{point}");
        let f = s.live_factor(far).unwrap();
        assert!((f - 5.0).abs() < 1e-3, "{point}: {f}");
    }
}

#[test]
fn with_no_unit_a_point_gives_its_distance_from_the_base_point() {
    // A point object at the base point: its extents are that point, so there is no unit.
    let mut s = Session::new();
    s.cmdline("POINT 5,5").unwrap();
    at_factor(&mut s, "5,5");
    assert_eq!(s.current_prompt().unwrap().factor_unit, None);
    assert!(near(s.live_factor(Vec2::new(8.0, 9.0)).unwrap(), 5.0));
    assert!(near(drag_scale(&s, Vec2::new(8.0, 9.0)), 5.0));
    // Construction lines only: no extents, no unit.
    let mut s = Session::new();
    s.cmdline("XLINE 0,0 1,1").unwrap();
    s.cmdline("").unwrap();
    at_factor(&mut s, "0,0");
    assert_eq!(s.current_prompt().unwrap().factor_unit, None);
    assert!(near(s.live_factor(Vec2::new(3.0, 4.0)).unwrap(), 5.0));
}

#[test]
fn an_object_the_scale_leaves_alone_is_left_out_of_the_unit_and_the_size() {
    // A long line on a locked layer stays where it is (SCALE leaves it alone), so only the free
    // line sets the size shown and the unit; Copy scales a copy of the locked line too, so then it
    // counts.
    let mut s = Session::new();
    let line = |s: &mut Session, b: [f64; 2]| s.execute("line", &serde_json::json!({"points": [[0, 0], b]})).unwrap();
    line(&mut s, [2000.0, 1000.0]);
    s.execute("layer.new", &serde_json::json!({"name": "L"})).unwrap();
    s.execute("layer.current", &serde_json::json!({"name": "L"})).unwrap();
    line(&mut s, [20000.0, 0.0]);
    s.execute("layer.current", &serde_json::json!({"name": "0"})).unwrap();
    s.execute("layer.set", &serde_json::json!({"name": "L", "locked": true})).unwrap();
    at_factor(&mut s, "0,0");
    let p = s.current_prompt().unwrap();
    assert_eq!(p.factor_size, Some([2000.0, 1000.0]), "{p:?}");
    assert!(near(p.factor_unit.unwrap(), Vec2::new(2000.0, 1000.0).len()), "{:?}", p.factor_unit);
    s.cmdline("C").unwrap();
    let p = s.current_prompt().unwrap();
    assert_eq!(p.factor_size, Some([20000.0, 1000.0]), "{p:?}");
    assert!(near(p.factor_unit.unwrap(), Vec2::new(20000.0, 1000.0).len()), "{:?}", p.factor_unit);
}
