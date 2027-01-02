//! A spline that is a chain of Béziers (an imported SVG path: every join a knot three times over)
//! keeps its curves under OFFSET, even where its joins turn a little because the file's numbers
//! are rounded. SPLINEDIT Close keeps the original curves, and Open removes the closing span.
//! Other splines, whatever their knots, keep what those commands did before.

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

/// Splines with knots of their own that are not chains of Béziers: a quadratic with knots off
/// the even spacing, an unclamped one, and a cubic with one join a knot twice over.
fn not_chains() -> Vec<Spline> {
    let v = Vec2::new;
    let control = vec![v(0.0, 0.0), v(3.0, 5.0), v(6.0, 1.0), v(8.0, -2.0), v(10.0, 3.0)];
    let quadratic = Spline { degree: 2, knots: vec![0.0, 0.0, 0.0, 0.3, 0.5, 1.0, 1.0, 1.0], control: control.clone(), ..Spline::default() };
    let unclamped = Spline { degree: 2, knots: (0..8).map(f64::from).collect(), control: control.clone(), ..Spline::default() };
    let mut double = control;
    double.push(v(12.0, 0.0));
    let double = Spline { degree: 3, knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0], control: double, ..Spline::default() };
    let out = vec![quadratic, unclamped, double];
    for sp in &out {
        assert!(sp.is_valid() && !sp.is_bezier_chain(), "{sp:?}");
        assert_ne!(sp.knots, Spline::from_control(sp.control.clone(), sp.degree).knots);
    }
    out
}

/// Open keeps the curve only of a chain of Béziers: any other closed spline without fit points,
/// whatever its knots, is rebuilt from its control points without the repeated closing one, so
/// the span back to the start is gone and the ends are apart.
#[test]
fn open_removes_the_last_span_of_an_already_closed_spline_with_nonuniform_knots() {
    let v = Vec2::new;
    let quadratic = Spline {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 0.3, 1.0, 1.0, 1.0],
        control: vec![v(0.0, 0.0), v(3.0, 5.0), v(6.0, 1.0), v(0.0, 0.0)],
        closed: true,
        ..Spline::default()
    };
    // The others loop back to their first control point, the knots clamped or not, one knot more
    // for the closing point.
    let more = [
        vec![0.0, 0.0, 0.0, 0.3, 0.5, 0.8, 1.0, 1.0, 1.0],
        (0..9).map(f64::from).collect(),
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 3.0, 3.0, 3.0, 3.0],
    ];
    let looped = not_chains().into_iter().zip(more).map(|(mut source, knots)| {
        let first = source.control[0];
        source.control.push(first);
        source.knots = knots;
        source.closed = true;
        source
    });
    for source in std::iter::once(quadratic).chain(looped) {
        assert!(source.is_valid() && !source.is_bezier_chain(), "{source:?}");
        let mut s = Session::new();
        let h = s.add_entity(EntityKind::Spline(source.clone())).unwrap();
        s.execute("splinedit", &json!({ "handle": h.hex(), "option": "open" })).unwrap();
        let open = last_spline(&s);
        let trimmed = source.control[..source.control.len() - 1].to_vec();
        assert_eq!(open, Spline::from_control(trimmed, source.degree), "from {source:?}");
        let (lo, hi) = open.domain();
        assert!(!open.closed && open.is_valid() && !open.eval(lo).near(open.eval(hi), 1e-9));
        // Opening it again changes nothing.
        s.execute("splinedit", &json!({ "handle": h.hex(), "option": "open" })).unwrap();
        assert_eq!(last_spline(&s), open);
    }
}

/// Close keeps the curve only of a chain of Béziers: any other spline without fit points,
/// unclamped knots or not, is rebuilt from its control points and the first one again, which
/// joins the ends of the curve, as it did before chains were kept.
#[test]
fn close_of_a_spline_with_unclamped_knots_joins_the_ends_of_the_curve() {
    let v = Vec2::new;
    let unclamped = Spline {
        degree: 2,
        knots: (0..7).map(f64::from).collect(),
        control: vec![v(0.0, 0.0), v(2.0, 4.0), v(6.0, 2.0), v(8.0, 0.0)],
        ..Spline::default()
    };
    for source in std::iter::once(unclamped).chain(not_chains()) {
        assert!(source.is_valid() && !source.is_bezier_chain(), "{source:?}");
        let mut s = Session::new();
        let h = s.add_entity(EntityKind::Spline(source.clone())).unwrap();
        s.execute("splinedit", &json!({ "handle": h.hex(), "option": "close" })).unwrap();
        let closed = last_spline(&s);
        let mut control = source.control.clone();
        control.push(source.control[0]);
        assert_eq!(closed, Spline { closed: true, ..Spline::from_control(control, source.degree) }, "from {source:?}");
        let (lo, hi) = closed.domain();
        assert!(closed.is_valid() && closed.eval(lo).near(closed.eval(hi), 1e-9), "{:?} and {:?}", closed.eval(lo), closed.eval(hi));
    }
}

/// The copy OFFSET makes of `source` by `distance` towards `side`.
fn offset_copy(source: &Spline, distance: f64, side: [f64; 2]) -> Spline {
    let mut s = Session::new();
    let h = s.add_entity(EntityKind::Spline(source.clone())).unwrap();
    s.execute("offset", &json!({ "handle": h.hex(), "distance": distance, "side": side })).unwrap();
    let copy = last_spline(&s);
    assert_ne!(&copy, source);
    copy
}

/// Where no spline follows the parallel curve, only a chain of Béziers gets more points the more
/// curves it has; any other spline gets the smooth curve through 41 points it always got.
#[test]
fn offset_adds_fallback_points_for_its_spans_only_on_a_chain() {
    // A wave through 41 fit points, offset past the centre of its bends.
    let wave: Vec<Vec2> = (0..=40).map(|i| Vec2::new(f64::from(i) * 50.0, if i % 2 == 0 { 0.0 } else { 30.0 })).collect();
    let source = Spline::from_fit_points(&wave);
    assert!(!source.is_bezier_chain());
    assert!(source.offset(40.0, 0.2).is_none() && source.offset(-40.0, 0.2).is_none());
    let copy = offset_copy(&source, 40.0, [1000.0, 300.0]);
    assert!(copy.is_valid() && copy.fit.len() <= 41, "{} points", copy.fit.len());
    // A long chain whose joins are corners.
    let source = chain(100, 0.3);
    assert!(source.is_bezier_chain());
    assert!(source.offset(1.0, 1e-2).is_none());
    let copy = offset_copy(&source, 1.0, [15.0, 20.0]);
    assert!(copy.is_valid() && copy.fit.len() > 41, "{} points", copy.fit.len());
}
