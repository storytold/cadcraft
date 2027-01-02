//! A spline that is a chain of Béziers (an imported SVG path: every join a knot three times over)
//! keeps its curves under OFFSET, even where its joins turn a little because the file's numbers
//! are rounded. SPLINEDIT Close keeps the original curves, and Open removes the closing span.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::{Line, Spline, Vec2};
use serde_json::json;

/// A chain of `curves` cubics from (0, 0) along x, 30 apart, as the SVG importer builds it. The
/// tangent at each join swings about 0.4 rad either way; the two curves at a join differ in
/// direction by `turn`.
fn chain(curves: usize, turn: f64) -> Spline {
    let join = |j: usize| Vec2::new(30.0 * j as f64, 0.0);
    let angle = |j: usize| if j.is_multiple_of(2) { 0.4 } else { -0.4 };
    let mut control = vec![join(0)];
    for j in 0..curves {
        control.push(join(j) + Vec2::from_angle(angle(j) + turn / 2.0) * 6.0);
        control.push(join(j + 1) - Vec2::from_angle(angle(j + 1) - turn / 2.0) * 6.0);
        control.push(join(j + 1));
    }
    let mut spline = Spline::from_control(control, 3);
    spline.knots = std::iter::once(0).chain((0..=curves).flat_map(|k| [k; 3])).chain(std::iter::once(curves)).map(|k| k as f64).collect();
    assert!(spline.is_valid());
    spline
}

fn last_spline(s: &Session) -> Spline {
    let d = s.doc().unwrap();
    let Some(e) = d.model.iter().last() else { panic!("empty drawing") };
    let EntityKind::Spline(sp) = &e.kind else { panic!("not a spline: {:?}", e.kind) };
    sp.clone()
}

/// The points of `copy` drawn closely.
fn drawn(copy: &Spline) -> Vec<Vec2> {
    copy.tessellate(1e-5)
}

fn distance_to(drawn: &[Vec2], p: Vec2) -> f64 {
    drawn.windows(2).map(|w| Line::new(w[0], w[1]).dist(p)).fold(f64::INFINITY, f64::min)
}

/// Whether `copy` still passes along all of `source` over `source`'s own range.
fn follows(copy: &Spline, source: &Spline) {
    let drawn = drawn(copy);
    let (lo, hi) = source.domain();
    for i in 0..=90 {
        let p = source.eval(lo + (hi - lo) * f64::from(i) / 90.0);
        assert!(distance_to(&drawn, p) < 1e-4, "the curves moved near {p:?}");
    }
}

#[test]
fn offset_of_a_long_chain_with_slightly_turning_joins_follows_the_exact_curve() {
    let source = chain(100, 0.002);
    let mut s = Session::new();
    let h = s.add_entity(EntityKind::Spline(source.clone())).unwrap();
    s.execute("offset", &json!({ "handle": h.hex(), "distance": 1.0, "side": [15.0, 20.0] })).unwrap();
    let copy = drawn(&last_spline(&s));
    let (lo, hi) = source.domain();
    // The parallel curve to the left of the chain, away from the joins: at a join itself it is
    // two points a little apart.
    let worst = (0..2000)
        .map(|i| {
            let t = lo + (hi - lo) * (f64::from(i) + 0.5) / 2000.0;
            distance_to(&copy, source.eval(t) + source.derivative(t).normalized().perp())
        })
        .fold(0.0, f64::max);
    assert!(worst < 0.05, "{worst} off the exact parallel curve");
}

#[test]
fn offset_of_a_closed_chain_with_slightly_turning_joins_follows_the_exact_curve() {
    // Eight cubics round a circle of radius 10, joins turning 0.002, the start as well.
    let step = std::f64::consts::FRAC_PI_4;
    // The handle length for an eighth of a turn: 4/3·tan(θ/4)·r.
    let handle = 4.0 / 3.0 * (step / 4.0).tan() * 10.0;
    let at = |j: u32| Vec2::from_angle(f64::from(j) * step) * 10.0;
    let turned = |j: u32, by: f64| Vec2::from_angle(f64::from(j) * step + std::f64::consts::FRAC_PI_2 + by);
    let mut control = vec![at(0)];
    for j in 0..8 {
        control.push(at(j) + turned(j, 0.001) * handle);
        control.push(at(j + 1) - turned(j + 1, -0.001) * handle);
        control.push(at(j + 1));
    }
    let mut source = Spline::from_control(control, 3);
    source.knots = std::iter::once(0).chain((0..=8).flat_map(|k| [k; 3])).chain(std::iter::once(8)).map(f64::from).collect();
    source.closed = true;
    assert!(source.is_valid());
    let mut s = Session::new();
    let h = s.add_entity(EntityKind::Spline(source)).unwrap();
    s.execute("offset", &json!({ "handle": h.hex(), "distance": 1.0, "side": [0.0, 0.0] })).unwrap();
    let copy = last_spline(&s);
    assert!(copy.closed);
    let copy = drawn(&copy);
    let worst =
        (0..400).map(|i| distance_to(&copy, Vec2::from_angle((f64::from(i) + 0.5) * std::f64::consts::TAU / 400.0) * 9.0)).fold(0.0, f64::max);
    assert!(worst < 0.05, "{worst} off the exact parallel curve");
}

#[test]
fn close_keeps_the_curves_of_a_chain_and_adds_a_line_back() {
    let source = chain(3, 0.0);
    let mut s = Session::new();
    let h = s.add_entity(EntityKind::Spline(source.clone())).unwrap();
    s.execute("splinedit", &json!({ "handle": h.hex(), "option": "close" })).unwrap();
    let closed = last_spline(&s);
    assert!(closed.closed && closed.is_valid());
    follows(&closed, &source);
    // The line back runs from the end of the chain to its start.
    assert!(distance_to(&drawn(&closed), Vec2::new(45.0, 0.0)) < 1e-4);
    let (clo, chi) = closed.domain();
    assert!(closed.eval(clo).near(closed.eval(chi), 1e-9));
}

#[test]
fn close_of_a_chain_whose_ends_meet_only_closes_it() {
    let mut source = chain(2, 0.0);
    let start = source.control[0];
    *source.control.last_mut().unwrap() = start;
    let mut s = Session::new();
    let h = s.add_entity(EntityKind::Spline(source.clone())).unwrap();
    s.execute("splinedit", &json!({ "handle": h.hex(), "option": "close" })).unwrap();
    let closed = last_spline(&s);
    assert!(closed.closed);
    assert_eq!((closed.knots, closed.control), (source.knots, source.control));
}

#[test]
fn open_keeps_the_curves_of_a_closed_chain() {
    let source = chain(3, 0.0);
    let mut s = Session::new();
    let h = s.add_entity(EntityKind::Spline(source.clone())).unwrap();
    s.execute("splinedit", &json!({ "handle": h.hex(), "option": "close" })).unwrap();
    s.execute("splinedit", &json!({ "handle": h.hex(), "option": "open" })).unwrap();
    let open = last_spline(&s);
    assert!(!open.closed && open.is_valid());
    let (lo, hi) = open.domain();
    assert!(open.eval(lo).near(source.eval(source.domain().0), 1e-9));
    assert!(open.eval(hi).near(source.eval(source.domain().1), 1e-9));
    assert!(!open.eval(lo).near(open.eval(hi), 1e-9));
    follows(&open, &source);
}

#[test]
fn open_removes_the_last_span_of_an_already_closed_spline_with_nonuniform_knots() {
    let v = Vec2::new;
    let source = Spline {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 0.3, 1.0, 1.0, 1.0],
        control: vec![v(0.0, 0.0), v(3.0, 5.0), v(6.0, 1.0), v(0.0, 0.0)],
        closed: true,
        ..Spline::default()
    };
    let mut s = Session::new();
    let h = s.add_entity(EntityKind::Spline(source.clone())).unwrap();
    s.execute("splinedit", &json!({ "handle": h.hex(), "option": "open" })).unwrap();
    let open = last_spline(&s);
    assert!(!open.closed && open.is_valid());
    let (lo, hi) = open.domain();
    assert!(hi < source.domain().1);
    assert!(!open.eval(lo).near(open.eval(hi), 1e-9));
    for i in 0..=10 {
        let t = lo + (hi - lo) * f64::from(i) / 10.0;
        assert!(open.eval(t).near(source.eval(t), 1e-9));
    }
    s.execute("splinedit", &json!({ "handle": h.hex(), "option": "open" })).unwrap();
    assert_eq!(last_spline(&s), open);
}

/// Without clamped knots the first and last control points are not on the curve: Close joins
/// the curve's own ends, as it does for any other spline.
#[test]
fn close_of_a_spline_with_unclamped_knots_joins_the_ends_of_the_curve() {
    let v = Vec2::new;
    let source = Spline {
        degree: 2,
        knots: (0..7).map(f64::from).collect(),
        control: vec![v(0.0, 0.0), v(2.0, 4.0), v(6.0, 2.0), v(8.0, 0.0)],
        ..Spline::default()
    };
    assert!(source.is_valid());
    let mut s = Session::new();
    let h = s.add_entity(EntityKind::Spline(source.clone())).unwrap();
    s.execute("splinedit", &json!({ "handle": h.hex(), "option": "close" })).unwrap();
    let closed = last_spline(&s);
    assert!(closed.closed && closed.is_valid());
    let (lo, hi) = closed.domain();
    assert!(closed.eval(lo).near(closed.eval(hi), 1e-9), "{:?} and {:?}", closed.eval(lo), closed.eval(hi));
    follows(&closed, &source);
}
