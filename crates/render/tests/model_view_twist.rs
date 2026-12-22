//! A model-space plot turned by the saved view twist keeps infinite lines parallel to the turned
//! geometry and leaves them out of the bounds, as in an unturned plot.

use cadcraft_doc::{Common, Drawing, EntityKind, Line, RayLine, Space};
use cadcraft_geom::{Vec2, Vec3};
use cadcraft_render::{Kind, Options, build_plot};

fn drawing() -> Drawing {
    let mut d = Drawing::new_imperial();
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(100.0, 0.0, 0.0), b: Vec3::new(110.0, 0.0, 0.0) })).unwrap();
    d.add(&Space::Model, Common::default(), EntityKind::XLine(RayLine { base: Vec3::new(105.0, 3.0, 0.0), dir: Vec3::new(1.0, 0.0, 0.0) })).unwrap();
    d
}

fn near(a: Vec2, b: Vec2) -> bool {
    (a - b).len() < 1e-9
}

#[test]
fn a_turned_plot_turns_an_xline_as_a_vector_and_keeps_it_out_of_the_bounds() {
    let d = drawing();
    let plain = build_plot(&d, &Space::Model, &Options::default());
    let c = Vec2::new(100.0, 0.0);
    let opts = Options { view_twist: std::f64::consts::FRAC_PI_2, view_center: c, ..Options::default() };
    let turned = build_plot(&d, &Space::Model, &opts);

    let inf = turned.prims.iter().find(|p| matches!(p.kind, Kind::Infinite { .. })).expect("the xline");
    let pts = turned.points(inf);
    // The base turns about the centre; the direction is a unit vector turned without it.
    assert!(near(pts[0], Vec2::new(97.0, 5.0)), "{:?}", pts[0]);
    assert!(near(pts[1], Vec2::new(0.0, 1.0)), "{:?}", pts[1]);

    // The line is turned from (100,0)-(110,0) to (100,0)-(100,10); the xline is not in the bounds.
    assert!(near(turned.bounds.min, Vec2::new(100.0, 0.0)) && near(turned.bounds.max, Vec2::new(100.0, 10.0)), "{:?}", turned.bounds);
    assert!(near(plain.bounds.min, Vec2::new(100.0, 0.0)) && near(plain.bounds.max, Vec2::new(110.0, 0.0)), "{:?}", plain.bounds);
}
