use super::{mode, osnap};
use cadcraft_doc::{Common, Drawing, EntityKind, Space};
use cadcraft_geom::{Ellipse, Spline, Vec2};

fn drawing(curve: Spline) -> Drawing {
    let mut doc = Drawing::new_imperial();
    doc.add(&Space::Model, Common::default(), EntityKind::Spline(curve)).unwrap();
    doc
}

fn hit(doc: &Drawing, at: Vec2, modes: u32) -> Option<(u32, Vec2)> {
    osnap(doc, &Space::Model, at + Vec2::new(0.002, -0.003), 0.01, modes, None, false).map(|h| (h.mode, h.point))
}

#[test]
fn spline_snap_closed_cubic_with_repeated_handles_and_a_narrow_span() {
    // A CAD export can store each straight side as an independent cubic with zero end derivatives.
    let a = Vec2::new(2.0, 3.0);
    let b = Vec2::new(15.0, 3.0);
    let c = Vec2::new(4.0, 9.0);
    let doc = drawing(Spline {
        control: vec![a, a, b, b, b, b, c, c, c, c, a, a],
        knots: [0.0, 0.2, 0.200001, 1.0].into_iter().flat_map(|t| [t; 4]).collect(),
        degree: 3,
        closed: true,
        ..Spline::default()
    });
    for p in [a, b, c] {
        let (m, q) = hit(&doc, p, mode::END | mode::NEA).unwrap();
        assert_eq!(m, mode::END);
        assert!(q.near(p, 1e-9));
        assert!(hit(&doc, p, mode::END | mode::OFF).is_none());
    }
    assert!(hit(&doc, (a + b) * 0.5, mode::END | mode::QUA).is_none());
}

#[test]
fn spline_snap_smooth_rational_loop_has_quadrants_but_no_false_endpoints() {
    let major = Vec2::new(4.0, 3.0);
    let ellipse = Ellipse::full(Vec2::ZERO, major, 0.5);
    let doc = drawing(Spline::from_ellipse(&ellipse).unwrap());
    assert!(hit(&doc, major, mode::END).is_none());
    // y(t) = 3 cos(t) + 2 sin(t). Its maximum lies strictly inside a knot span.
    let top = ellipse.at_param(2.0_f64.atan2(3.0));
    let (m, q) = hit(&doc, top, mode::QUA | mode::NEA).unwrap();
    assert_eq!(m, mode::QUA);
    assert!(q.near(top, 1e-8));
    assert!(hit(&doc, top, mode::END).is_none());
    let circle = drawing(Spline::from_ellipse(&Ellipse::full(Vec2::ZERO, Vec2::X, 1.0)).unwrap());
    for p in [Vec2::X, Vec2::Y, -Vec2::X, -Vec2::Y] {
        assert!(hit(&circle, p, mode::QUA).unwrap().1.near(p, 1e-9));
        assert!(hit(&circle, p, mode::END).is_none());
    }
}

#[test]
fn spline_snap_open_kink_keeps_both_ends_and_skips_collinear_joins() {
    let a = Vec2::ZERO;
    let b = Vec2::new(5.0, 0.0);
    let c = Vec2::new(5.0, 6.0);
    let doc = drawing(Spline::from_control(vec![a, Vec2::X, b, c], 1));
    for p in [a, b, c] {
        assert!(hit(&doc, p, mode::END).unwrap().1.near(p, 1e-9));
    }
    assert!(hit(&doc, Vec2::X, mode::END).is_none());
}

#[test]
fn spline_snap_separates_two_close_turns_in_one_cubic_span() {
    // y'(t) = 300 (t - 0.27) (t - 0.28). Both turns fit between adjacent uniform samples.
    let doc = drawing(Spline::from_control(vec![Vec2::ZERO, Vec2::new(100.0, 7.56), Vec2::new(200.0, -12.38), Vec2::new(300.0, 40.18)], 3));
    for t in [0.27, 0.28] {
        let p = Vec2::new(300.0 * t, t * (22.68 + t * (-82.5 + 100.0 * t)));
        assert!(hit(&doc, p, mode::QUA).unwrap().1.near(p, 1e-8));
    }
}
