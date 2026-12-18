//! SCALE's factor prompt asks for a factor, not a point (#3788): Dynamic Input shows one number
//! box holding the live factor and the selection's size at that factor. Typed factors, picked
//! points, Copy and Reference scale as before.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2;

/// A session with an open 2000 x 1000 frame of two lines, (0,0)-(2000,0) and (2000,0)-(2000,1000).
fn frame() -> Session {
    let mut s = Session::new();
    s.cmdline("LINE 0,0 2000,0 2000,1000").unwrap();
    s.cmdline("").unwrap();
    s
}

/// SCALE of everything, at "Specify scale factor" with the base point at `base`.
fn at_factor(s: &mut Session, base: &str) {
    s.cmdline("SCALE").unwrap();
    s.cmdline("ALL").unwrap();
    s.cmdline("").unwrap();
    s.cmdline(base).unwrap();
}

/// The lines' lengths, in drawing order.
fn lengths(s: &Session) -> Vec<f64> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.a.xy().dist(l.b.xy())) } else { None }).collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9 * b.abs().max(1.0)
}

#[test]
fn the_factor_prompt_asks_for_a_factor_with_the_selection_size() {
    let mut s = frame();
    s.cmdline("SCALE").unwrap();
    s.cmdline("ALL").unwrap();
    s.cmdline("").unwrap();
    // The base point prompt is a point prompt.
    let p = s.current_prompt().unwrap();
    assert!(!p.factor && p.factor_size.is_none(), "{p:?}");
    s.cmdline("0,0").unwrap();
    let p = s.current_prompt().unwrap();
    assert_eq!(p.message, "Specify scale factor");
    assert!(p.factor, "{p:?}");
    assert_eq!(p.factor_size, Some([2000.0, 1000.0]));
    // The prompt still takes a point or a number, from the base point.
    assert!(p.accept.point && p.accept.number && p.base == Some(Vec2::ZERO), "{p:?}");
}

#[test]
fn the_selection_size_is_known_with_a_selection_made_first() {
    let mut s = frame();
    s.cmdline("SELECT ALL").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(s.selection().len(), 2);
    s.cmdline("SCALE").unwrap();
    s.cmdline("5,5").unwrap();
    let p = s.current_prompt().unwrap();
    assert!(p.factor && p.factor_size == Some([2000.0, 1000.0]), "{p:?}");
}

#[test]
fn a_selection_with_no_finite_extents_has_no_size() {
    let mut s = Session::new();
    s.cmdline("XLINE 0,0 1,1").unwrap();
    s.cmdline("").unwrap();
    at_factor(&mut s, "0,0");
    let p = s.current_prompt().unwrap();
    assert!(p.factor && p.factor_size.is_none(), "{p:?}");
}

#[test]
fn the_live_factor_is_the_factor_the_preview_is_drawn_at() {
    let mut s = frame();
    assert_eq!(s.live_factor(Vec2::new(3.0, 4.0)), None, "no command");
    s.cmdline("SCALE").unwrap();
    s.cmdline("ALL").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(s.live_factor(Vec2::new(3.0, 4.0)), None, "at the base point prompt");
    s.cmdline("0,0").unwrap();
    for c in [Vec2::new(3.0, 4.0), Vec2::new(-0.3, 0.4), Vec2::new(1500.0, 2000.0)] {
        let f = s.live_factor(c).unwrap();
        assert!(near(f, c.dist(Vec2::ZERO)), "{c:?}: {f}");
        let (drag, _) = s.drag(c).unwrap();
        assert!(near(drag.matrix.scale_factor(), f), "{c:?}: drag at {} vs {f}", drag.matrix.scale_factor());
        assert!(drag.matrix.apply(Vec2::ZERO).dist(Vec2::ZERO) < 1e-9, "scaled about the base point");
    }
    // On the base point there is no factor to show.
    assert_eq!(s.live_factor(Vec2::ZERO), None);
}

#[test]
fn reference_and_other_commands_show_no_live_factor() {
    let mut s = frame();
    at_factor(&mut s, "0,0");
    s.cmdline("R").unwrap();
    let p = s.current_prompt().unwrap();
    assert!(!p.factor, "{p:?}");
    assert_eq!(s.live_factor(Vec2::new(3.0, 4.0)), None);
    s.cmdline("10").unwrap();
    // "Specify new length" asks for a length from the base point.
    let p = s.current_prompt().unwrap();
    assert!(!p.factor && p.distance, "{p:?}");
    assert_eq!(s.live_factor(Vec2::new(3.0, 4.0)), None);
    s.cancel();
    s.set_selection(Vec::new());

    s.cmdline("ROTATE").unwrap();
    s.cmdline("ALL").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("0,0").unwrap();
    let p = s.current_prompt().unwrap();
    assert!(!p.factor && p.factor_size.is_none(), "{p:?}");
    assert_eq!(s.live_factor(Vec2::new(3.0, 4.0)), None);
}

#[test]
fn typed_and_picked_factors_scale_as_before() {
    // A typed factor.
    let mut s = frame();
    at_factor(&mut s, "0,0");
    s.cmdline("1.5").unwrap();
    assert!(s.running.is_none());
    assert_eq!(lengths(&s), vec![3000.0, 1500.0]);
    // Enter takes the last factor.
    at_factor(&mut s, "0,0");
    s.cmdline("").unwrap();
    assert_eq!(lengths(&s), vec![4500.0, 2250.0]);
    // A picked point: its distance from the base point.
    let mut s = frame();
    at_factor(&mut s, "0,0");
    s.cmdline("0,2").unwrap();
    assert_eq!(lengths(&s), vec![4000.0, 2000.0]);
}

#[test]
fn copy_and_reference_scale_as_before() {
    let mut s = frame();
    at_factor(&mut s, "0,0");
    s.cmdline("C").unwrap();
    s.cmdline("0.5").unwrap();
    assert_eq!(lengths(&s), vec![2000.0, 1000.0, 1000.0, 500.0]);
    let mut s = frame();
    at_factor(&mut s, "0,0");
    s.cmdline("R").unwrap();
    s.cmdline("1000").unwrap();
    s.cmdline("250").unwrap();
    assert_eq!(lengths(&s), vec![500.0, 250.0]);
}

#[test]
fn a_typed_factor_scales_only_when_scale_applies_it() {
    // At or below 1e-12 a typed factor ends SCALE with nothing scaled; just above, it scales. The
    // factor box's size note uses the same rule, `applied_scale_factor`.
    for (typed, want) in [("1e-12", None), ("1e-13", None), ("2e-12", Some(2e-12))] {
        let mut s = frame();
        at_factor(&mut s, "0,0");
        s.cmdline(typed).unwrap();
        assert!(s.running.is_none(), "{typed}: SCALE still running");
        let l = lengths(&s);
        match want {
            None => assert_eq!(l, vec![2000.0, 1000.0], "{typed}"),
            Some(f) => assert!((l[0] / (2000.0 * f) - 1.0).abs() < 1e-9 && (l[1] / (1000.0 * f) - 1.0).abs() < 1e-9, "{typed}: {l:?}"),
        }
    }
}

#[test]
fn a_small_accepted_factor_is_shown_drawn_and_applied_alike() {
    // A factor between the 1e-12 a pick needs and 1e-9. The factor box shows the live factor and
    // the selection's size at it; the drag, the preview and the pick use that same factor.
    let mut s = frame();
    at_factor(&mut s, "0,0");
    let c = Vec2::new(1e-10, 0.0);
    let f = s.live_factor(c).unwrap();
    let same = |a: f64, b: f64| (a / b - 1.0).abs() < 1e-9;
    assert!(same(f, 1e-10), "{f}");
    let [w, h] = s.current_prompt().unwrap().factor_size.unwrap();
    let shown = [w * f, h * f];
    let drag = s.drag(c).unwrap().0.matrix.scale_factor();
    assert!(same(drag, f), "drag drawn at {drag} for {f}");
    // The frame's lines run along its width and its height, and come first in the preview, before
    // the rubber band.
    let line_lengths = |es: &[cadcraft_engine::doc::Entity]| -> Vec<f64> {
        es.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.a.xy().dist(l.b.xy())) } else { None }).collect()
    };
    let drawn = line_lengths(&s.preview(c));
    assert!(drawn.len() >= 2 && same(drawn[0], shown[0]) && same(drawn[1], shown[1]), "{drawn:?} for {shown:?}");
    // On the base point a pick is refused, and the preview is still drawn, shrunk almost to it.
    assert_eq!(s.live_factor(Vec2::ZERO), None);
    let k = s.drag(Vec2::ZERO).unwrap().0.matrix.scale_factor();
    assert!(k.is_finite() && k > 0.0 && k < 1e-6, "{k}");
    s.cmdline("0.0000000001,0").unwrap();
    let l = lengths(&s);
    assert!(same(l[0], shown[0]) && same(l[1], shown[1]), "{l:?} for {shown:?}");
}
