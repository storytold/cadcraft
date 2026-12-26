//! OFFSET of a spline makes a spline with as few points as its shape needs (issue #4200): every
//! copy had about 40, however simple the curve, and a long one was not followed closely.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::{Line, Spline, Vec2};
use serde_json::json;

fn offset(typed: &str, distance: f64, side: [f64; 2]) -> (Spline, Spline) {
    let mut s = Session::new();
    s.script(typed).unwrap();
    let last = |s: &Session| {
        let d = s.doc().unwrap();
        let e = d.model.iter().last().unwrap();
        let EntityKind::Spline(sp) = &e.kind else { panic!("not a spline: {:?}", e.kind) };
        (e.handle.hex(), sp.clone())
    };
    let (h, source) = last(&s);
    s.execute("offset", &json!({ "handle": h, "distance": distance, "side": side })).unwrap();
    let (copy, made) = last(&s);
    assert_ne!(copy, h);
    (source, made)
}

/// The largest difference from `distance` between the copy and the curve it was made from.
fn error(source: &Spline, copy: &Spline, distance: f64) -> f64 {
    let drawn = source.tessellate(1e-5);
    let gap = |p: Vec2| drawn.windows(2).map(|w| Line::new(w[0], w[1]).dist(p)).fold(f64::INFINITY, f64::min);
    copy.tessellate(1e-2).into_iter().map(|p| (gap(p) - distance).abs()).fold(0.0, f64::max)
}

#[test]
fn an_offset_spline_has_the_points_its_shape_needs() {
    // A gentle arch: a copy with a few more points than the original.
    let (source, copy) = offset("SPLINE 0,0 20,30 50,40 80,30 100,0\n\n", 5.0, [50.0, 60.0]);
    assert!(copy.fit.len() < 4 * source.fit.len(), "{} points", copy.fit.len());
    assert!(error(&source, &copy, 5.0) < 0.05);

    // A long wave needs more, and gets them: it is followed closely too.
    let wave: String = (0..=40).map(|i| format!("{},{} ", i * 50, if i % 2 == 0 { 0 } else { 30 })).collect();
    let (source, copy) = offset(&format!("SPLINE {wave}\n\n"), 5.0, [1000.0, 300.0]);
    assert!(copy.fit.len() > source.fit.len());
    assert!(error(&source, &copy, 5.0) < 0.1, "{}", error(&source, &copy, 5.0));

    // Past the centre of a bend the parallel curve is not smooth; there is still a copy.
    let (_, copy) = offset("SPLINE 0,0 9,30 10,31 11,30 20,0\n\n", 6.0, [10.0, 10.0]);
    assert!(copy.is_valid() && copy.fit.len() > 2);
}
