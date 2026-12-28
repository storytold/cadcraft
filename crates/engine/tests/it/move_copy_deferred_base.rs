//! #3481: a perpendicular or tangent picked at MOVE's and COPY's base point prompt waits for the
//! second point, as LINE's first point does. The base is then the foot of the perpendicular from
//! the second point onto the object, or the tangent point seen from it.

use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::snap::{Deferred, SnapCurve, mode};
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

fn handle(r: &Value) -> Handle {
    Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap()
}

/// The centers of every circle, sorted by x.
fn centers(s: &Session) -> Vec<Vec2> {
    let mut v: Vec<Vec2> =
        s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Circle(c) = &e.kind { Some(c.center.xy()) } else { None }).collect();
    v.sort_by(|a, b| a.x.total_cmp(&b.x));
    v
}

/// A session with a circle at (20, 5) selected, and `command` started at its base point prompt.
fn at_base_point(command: &str) -> Session {
    let mut s = Session::new();
    s.execute("setvar", &json!({ "name": "COPYMODE", "value": 0 })).unwrap();
    let c = handle(&s.execute("circle", &json!({ "center": [20, 5], "radius": 1 })).unwrap());
    s.set_selection(vec![c]);
    s.cmdline(command).unwrap();
    let prompt = s.current_prompt().unwrap();
    assert!(prompt.message.starts_with("Specify base point") && prompt.deferred, "{prompt:?}");
    s
}

/// Perpendicular to the Y axis, picked at (0, 3).
fn per_y_axis() -> Deferred {
    Deferred { mode: mode::PER, curve: SnapCurve::Line { a: Vec2::new(0.0, -10.0), b: Vec2::new(0.0, 10.0) }, at: Vec2::new(0.0, 3.0) }
}

#[test]
fn move_resolves_a_perpendicular_base_from_the_second_point() {
    let mut s = at_base_point("move");
    s.input(Input::Deferred(per_y_axis())).unwrap();
    assert!(s.running.is_some(), "still asking for the second point");
    // The foot of the perpendicular from (5, 7) is (0, 7): the circle moves by (5, 0).
    s.cmdline("5,7").unwrap();
    assert!(s.running.is_none());
    assert_eq!(centers(&s), [Vec2::new(25.0, 5.0)]);
}

#[test]
fn move_resolves_a_tangent_base_from_the_second_point() {
    let mut s = at_base_point("move");
    let tan = Deferred { mode: mode::TAN, curve: SnapCurve::Circle { center: Vec2::ZERO, radius: 5.0 }, at: Vec2::new(3.0, 4.0) };
    s.input(Input::Deferred(tan)).unwrap();
    s.cmdline("10,0").unwrap();
    // The tangent point from (10, 0) on the side that was picked is (2.5, 4.33…).
    let t = Vec2::new(2.5, 75f64.sqrt() / 2.0);
    let moved = centers(&s)[0];
    assert!(moved.near(Vec2::new(20.0, 5.0) + (Vec2::new(10.0, 0.0) - t), 1e-9), "{moved:?}");
}

#[test]
fn copy_keeps_the_resolved_base_for_later_copies() {
    let mut s = at_base_point("copy");
    s.input(Input::Deferred(per_y_axis())).unwrap();
    s.cmdline("5,7").unwrap();
    // The base is now (0, 7) for every further copy.
    s.cmdline("10,7").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(centers(&s), [Vec2::new(20.0, 5.0), Vec2::new(25.0, 5.0), Vec2::new(30.0, 5.0)]);
}

#[test]
fn a_perpendicular_with_no_foot_from_the_second_point_asks_again() {
    let mut s = at_base_point("move");
    let per = Deferred { mode: mode::PER, curve: SnapCurve::Arc { center: Vec2::ZERO, radius: 5.0, start: 0.0, end: 1.0 }, at: Vec2::new(4.0, 3.0) };
    s.input(Input::Deferred(per)).unwrap();
    // From (0, -8) the feet on the arc's circle are (0, ±5), both off the arc's sweep.
    s.cmdline("0,-8").unwrap();
    // The prompt says why, as a fixed English sentence the interface translates.
    let prompt = s.current_prompt().unwrap();
    assert_eq!(prompt.message, "No perpendicular from that point. Specify another second point");
    assert!(s.running.is_some() && centers(&s) == [Vec2::new(20.0, 5.0)], "nothing moved and it asks again");
    // Anything but a point keeps asking, without an untranslated line in the history.
    s.input(Input::Text("x".into())).unwrap();
    assert!(s.running.is_some() && !s.log.iter().any(|l| l.contains("second point.")), "{:?}", s.log);
    // A point with a foot then moves the circle: from (8, 6) the foot is (4, 3).
    s.cmdline("8,6").unwrap();
    assert_eq!(centers(&s), [Vec2::new(24.0, 8.0)]);
}

/// The same for a tangent: inside the circle there is no tangent point, and the prompt says so.
#[test]
fn a_tangent_with_no_tangent_point_from_the_second_point_asks_again() {
    let mut s = at_base_point("move");
    let tan = Deferred { mode: mode::TAN, curve: SnapCurve::Circle { center: Vec2::ZERO, radius: 5.0 }, at: Vec2::new(3.0, 4.0) };
    s.input(Input::Deferred(tan)).unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "Specify second point");
    s.cmdline("1,1").unwrap();
    assert_eq!(s.current_prompt().unwrap().message, "No tangent from that point. Specify another second point");
    assert!(s.running.is_some() && centers(&s) == [Vec2::new(20.0, 5.0)], "nothing moved and it asks again");
}

/// #3693: with no base yet there is no displacement to fall back on, so Enter ends the command,
/// also after a second point that gave no base, and the prompt offers it.
#[test]
fn enter_at_the_second_point_ends_with_nothing_moved_or_copied() {
    let tan = Deferred { mode: mode::TAN, curve: SnapCurve::Circle { center: Vec2::ZERO, radius: 5.0 }, at: Vec2::new(3.0, 4.0) };
    for command in ["move", "copy"] {
        for (base, points) in [(per_y_axis(), ""), (tan, "1,1")] {
            for end in ["", "exit"] {
                let mut s = at_base_point(command);
                s.input(Input::Deferred(base)).unwrap();
                if !points.is_empty() {
                    s.cmdline(points).unwrap();
                }
                assert_eq!(s.current_prompt().unwrap().default.as_deref(), Some("Exit"), "{command}");
                s.cmdline(end).unwrap();
                assert!(s.running.is_none(), "{command}: {end:?} ends it");
                assert_eq!(centers(&s), [Vec2::new(20.0, 5.0)], "{command}");
            }
        }
    }
}
