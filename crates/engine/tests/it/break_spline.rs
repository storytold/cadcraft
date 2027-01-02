//! BREAKATPOINT, and BREAK at one point, split an open spline into two splines that meet at the
//! point and together follow the original curve (#3775); a point at an end is refused as before.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::{FitOptions, KnotParam, Line, Spline, Vec2};
use serde_json::{Value, json};

fn handle(v: &Value) -> Handle {
    Handle::parse_hex(v.get("handle").unwrap_or(&v["handles"][0]).as_str().unwrap()).unwrap()
}

fn splines(s: &Session) -> Vec<Spline> {
    s.doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Spline(sp) => Some(sp.clone()),
            _ => None,
        })
        .collect()
}

fn ends(sp: &Spline) -> (Vec2, Vec2) {
    let (lo, hi) = sp.domain();
    (sp.eval(lo), sp.eval(hi))
}

/// Distance from `p` to the curve, against a fine polyline of it.
fn dist_to(sp: &Spline, p: Vec2) -> f64 {
    sp.tessellate(1e-7).windows(2).map(|w| Line::new(w[0], w[1]).closest(p).dist(p)).fold(f64::INFINITY, f64::min)
}

fn samples(sp: &Spline) -> Vec<Vec2> {
    let (lo, hi) = sp.domain();
    (0..=40).map(|i| sp.eval(lo + (hi - lo) * f64::from(i) / 40.0)).collect()
}

/// `pieces` meet at `at`, run from the original's start to its end, lie on it, and cover it.
fn assert_split_keeps_the_curve(orig: &Spline, pieces: &[Spline], at: Vec2) {
    let [a, b] = pieces else { panic!("expected two splines, got {}", pieces.len()) };
    let tol = 1e-6;
    let ((a0, a1), (b0, b1)) = (ends(a), ends(b));
    let (o0, o1) = ends(orig);
    assert!(a1.near(b0, tol), "the pieces don't meet: {a1:?} vs {b0:?}");
    assert!(a1.near(at, 1e-4), "the pieces meet at {a1:?}, not at the break point {at:?}");
    assert!(a0.near(o0, tol) && b1.near(o1, tol), "the pieces don't keep the original's ends");
    for p in samples(a).into_iter().chain(samples(b)) {
        assert!(dist_to(orig, p) < 1e-5, "{p:?} is off the original curve");
    }
    for p in samples(orig) {
        assert!(dist_to(a, p).min(dist_to(b, p)) < 1e-5, "{p:?} of the original is on neither piece");
    }
}

#[test]
fn breakatpoint_splits_an_open_fit_spline_at_a_fit_point() {
    let mut s = Session::new();
    let r = s.execute("spline", &json!({ "fit": [[10, 45], [30, 60], [50, 65], [70, 60], [90, 45]] })).unwrap();
    let h = handle(&r);
    let orig = splines(&s).remove(0);
    // On the start point, and far off past the end (it projects onto the end), the break is
    // refused as before and the spline stays whole.
    for at in [[10, 45], [500, 45]] {
        let r = s.execute("breakatpoint", &json!({ "handle": h.hex(), "at": at }));
        assert!(r.is_err_and(|e| e.to_string().contains("Cannot break that object.")), "{at:?}");
        assert_eq!(splines(&s), vec![orig.clone()], "{at:?}");
    }
    let r = s.execute("breakatpoint", &json!({ "handle": h.hex(), "at": [50, 65] })).unwrap();
    assert_eq!(r["handles"].as_array().map(Vec::len), Some(2), "{r}");
    assert_split_keeps_the_curve(&orig, &splines(&s), Vec2::new(50.0, 65.0));

    // Saved and read back, the drawing still holds the two splines meeting at the point.
    let text = cadcraft_io::write_dxf(s.doc().unwrap());
    let read = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let back: Vec<Spline> = read
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Spline(sp) => Some(sp.clone()),
            _ => None,
        })
        .collect();
    assert_split_keeps_the_curve(&orig, &back, Vec2::new(50.0, 65.0));

    s.execute("undo", &json!({})).unwrap();
    assert_eq!(splines(&s), vec![orig]);
}

#[test]
fn break_with_the_same_point_twice_splits_an_open_spline() {
    let fit = json!({ "fit": [[10, -65], [30, -50], [50, -45], [70, -50], [90, -65]] });
    let at = Vec2::new(50.0, -45.0);
    // The command's JSON form, with the second point left out or given again.
    for second in [None, Some([50, -45])] {
        let mut s = Session::new();
        let h = handle(&s.execute("spline", &fit).unwrap());
        let orig = splines(&s).remove(0);
        let mut p = json!({ "handle": h.hex(), "p1": [50, -45] });
        if let Some(p2) = second {
            p["p2"] = json!(p2);
        }
        s.execute("break", &p).unwrap();
        assert_split_keeps_the_curve(&orig, &splines(&s), at);
    }
    // At the prompts: pick the spline, First point, the same point twice.
    let mut s = Session::new();
    s.execute("spline", &fit).unwrap();
    let orig = splines(&s).remove(0);
    s.script("BR 30,-50 F 50,-45 50,-45\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(!s.log.iter().any(|l| l.contains("Cannot break")), "{:?}", s.log);
    assert_split_keeps_the_curve(&orig, &splines(&s), at);
}

#[test]
fn breakatpoint_splits_a_rational_spline_at_one_of_its_knots() {
    let mut s = Session::new();
    let mut sp = Spline::from_control(
        vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 20.0), Vec2::new(25.0, -5.0), Vec2::new(40.0, 15.0), Vec2::new(55.0, 0.0), Vec2::new(70.0, 10.0)],
        3,
    );
    sp.weights = vec![1.0, 2.5, 0.4, 1.7, 0.8, 1.0];
    let (lo, hi) = sp.domain();
    let knot = sp.knots.iter().copied().find(|k| *k > lo && *k < hi).unwrap();
    let at = sp.eval(knot);
    let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
    s.execute("breakatpoint", &json!({ "handle": h.hex(), "at": [at.x, at.y] })).unwrap();
    assert_split_keeps_the_curve(&sp, &splines(&s), at);
}

/// A polyline-like spline (degree 1) through `pts` with the given interior knots.
fn linear_spline(pts: [(f64, f64); 4], inner: [f64; 2]) -> Spline {
    Spline {
        degree: 1,
        knots: vec![0.0, 0.0, inner[0], inner[1], 1.0, 1.0],
        control: pts.iter().map(|(x, y)| Vec2::new(*x, *y)).collect(),
        ..Spline::default()
    }
}

/// A knot span can be very short in parameter and long on the drawing. The point picked on such
/// a span is still found, so the pieces meet there and not on a longer span far from the pick.
#[test]
fn breakatpoint_finds_the_point_on_a_knot_span_that_is_short_in_parameter() {
    let mut s = Session::new();
    let sp = linear_spline([(0.0, 0.0), (50.0, 50.0), (0.0, 0.0), (100.0, 0.0)], [0.0001, 0.0002]);
    let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
    s.execute("breakatpoint", &json!({ "handle": h.hex(), "at": [50, 50] })).unwrap();
    assert_split_keeps_the_curve(&sp, &splines(&s), Vec2::new(50.0, 50.0));
}

/// Two picks at the ends of such a span are close in parameter and far apart on the drawing:
/// BREAK removes what lies between them, it does not take them for one point. Nor on a curve
/// far from the origin, whose coordinates are large and whose size is not.
#[test]
fn break_between_two_points_on_a_short_knot_span_removes_what_lies_between() {
    let far = 1e12;
    let bent = [(0.0, 0.0), (0.0, 10.0), (100.0, 10.0), (100.0, 0.0)];
    let straight_far_off = [(-1000.0, far), (0.0, far), (100.0, far), (1000.0, far)];
    for pts in [bent, straight_far_off] {
        let mut s = Session::new();
        let h = s.add_entity(EntityKind::Spline(linear_spline(pts, [0.5, 0.500_000_000_5]))).unwrap();
        let (gap_from, gap_to) = (Vec2::new(pts[1].0, pts[1].1), Vec2::new(pts[2].0, pts[2].1));
        s.execute("break", &json!({ "handle": h.hex(), "p1": [gap_from.x, gap_from.y], "p2": [gap_to.x, gap_to.y] })).unwrap();
        let pieces = splines(&s);
        let [a, b] = pieces.as_slice() else { panic!("expected two splines, got {} ({pts:?})", pieces.len()) };
        assert!(ends(a).1.near(gap_from, 1e-4) && ends(b).0.near(gap_to, 1e-4), "{:?} {:?}", ends(a), ends(b));
        for p in [a, b] {
            assert!(dist_to(p, (gap_from + gap_to) / 2.0) > 1.0, "the stretch between the two points is still there ({pts:?})");
        }
    }
}

/// The part of the curve before the first point can be very short in parameter too, and long on
/// the drawing. It is a piece like any other: a break keeps it, and a split there is no split at
/// the end of the curve.
#[test]
fn a_break_keeps_the_piece_before_it_that_is_short_in_parameter() {
    let sp = linear_spline([(0.0, 0.0), (50.0, 50.0), (100.0, 50.0), (100.0, 0.0)], [5e-10, 0.5]);
    let (corner, next) = (Vec2::new(50.0, 50.0), Vec2::new(100.0, 50.0));

    let mut s = Session::new();
    let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
    s.execute("break", &json!({ "handle": h.hex(), "p1": [corner.x, corner.y], "p2": [next.x, next.y] })).unwrap();
    let pieces = splines(&s);
    let [a, b] = pieces.as_slice() else { panic!("expected two splines, got {}", pieces.len()) };
    assert!(ends(a).0.near(ends(&sp).0, 1e-6) && ends(a).1.near(corner, 1e-4), "the piece before the break: {:?}", ends(a));
    assert!(ends(b).0.near(next, 1e-4) && ends(b).1.near(ends(&sp).1, 1e-6), "the piece after the break: {:?}", ends(b));

    let mut s = Session::new();
    let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
    s.execute("breakatpoint", &json!({ "handle": h.hex(), "at": [corner.x, corner.y] })).unwrap();
    assert_split_keeps_the_curve(&sp, &splines(&s), corner);
}

/// One knot layout for [`a_break_leaves_what_is_outside_its_two_points_whatever_the_knots`]: a
/// degree 1 spline (it runs through its control points), the two points of the break, the ends
/// of the pieces that must be left, a point of the curve that must still be on one of them and
/// one that must be gone.
struct KnotCase {
    knots: &'static [f64],
    control: &'static [(f64, f64)],
    points: [(f64, f64); 2],
    left: &'static [[(f64, f64); 2]],
    kept: Option<(f64, f64)>,
    gone: (f64, f64),
}

/// A break leaves exactly what lies before its first point and after its second, however the
/// knots lie: a whole parameter range shorter than the smallest step a cut is usually made at
/// (broken from end to end, and inside), a first span that short, two knots that close together
/// with a stretch before them that leaves its start and comes back to it, and a range so short
/// that no single f64 factor makes it long.
#[test]
fn a_break_leaves_what_is_outside_its_two_points_whatever_the_knots() {
    let line: &[(f64, f64)] = &[(0.0, 0.0), (100.0, 0.0)];
    let cases = [
        KnotCase { knots: &[0.0, 0.0, 5e-13, 5e-13], control: line, points: [(0.0, 0.0), (100.0, 0.0)], left: &[], kept: None, gone: (50.0, 0.0) },
        KnotCase {
            knots: &[0.0, 0.0, 5e-13, 5e-13],
            control: line,
            points: [(25.0, 0.0), (75.0, 0.0)],
            left: &[[(0.0, 0.0), (25.0, 0.0)], [(75.0, 0.0), (100.0, 0.0)]],
            kept: Some((10.0, 0.0)),
            gone: (50.0, 0.0),
        },
        KnotCase {
            knots: &[0.0, 0.0, 5e-13, 0.5, 1.0, 1.0],
            control: &[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (200.0, 100.0)],
            points: [(0.0, 0.0), (100.0, 0.0)],
            left: &[[(100.0, 0.0), (200.0, 100.0)]],
            kept: Some((100.0, 100.0)),
            gone: (50.0, 0.0),
        },
        KnotCase {
            knots: &[0.0, 0.0, 0.1, 0.25, 0.250_000_000_000_5, 1.0, 1.0],
            control: &[(0.0, 0.0), (50.0, 50.0), (1e-8, 0.0), (0.0, -10.0), (100.0, -10.0)],
            points: [(1e-8, 0.0), (50.0, -10.0)],
            left: &[[(0.0, 0.0), (1e-8, 0.0)], [(50.0, -10.0), (100.0, -10.0)]],
            kept: Some((50.0, 50.0)),
            gone: (0.0, -10.0),
        },
        KnotCase {
            knots: &[1e-292, 1e-292, 2e-292, 2e-292],
            control: line,
            points: [(25.0, 0.0), (75.0, 0.0)],
            left: &[[(0.0, 0.0), (25.0, 0.0)], [(75.0, 0.0), (100.0, 0.0)]],
            kept: Some((10.0, 0.0)),
            gone: (50.0, 0.0),
        },
    ];
    let at = |p: (f64, f64)| Vec2::new(p.0, p.1);
    for KnotCase { knots, control, points: [p1, p2], left, kept, gone } in cases {
        let sp = Spline { degree: 1, knots: knots.to_vec(), control: control.iter().map(|p| at(*p)).collect(), ..Spline::default() };
        let mut s = Session::new();
        let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
        s.execute("break", &json!({ "handle": h.hex(), "p1": [p1.0, p1.1], "p2": [p2.0, p2.1] })).unwrap();
        let pieces = splines(&s);
        assert_eq!(pieces.len(), left.len(), "pieces left of {knots:?} broken from {p1:?} to {p2:?}");
        for (piece, [from, to]) in pieces.iter().zip(left) {
            assert!(ends(piece).0.near(at(*from), 1e-6) && ends(piece).1.near(at(*to), 1e-6), "{:?} for {from:?} to {to:?} ({knots:?})", ends(piece));
            assert!(samples(piece).into_iter().all(|p| dist_to(&sp, p) < 1e-5), "a piece is off the original ({knots:?})");
        }
        let on_a_piece = |p: (f64, f64)| pieces.iter().any(|piece| dist_to(piece, at(p)) < 1e-5);
        assert!(kept.is_none_or(on_a_piece), "{kept:?} outside the two points is gone ({knots:?})");
        assert!(!on_a_piece(gone), "{gone:?} between the two points is still there ({knots:?})");
    }
}

/// Two knots can lie much closer to each other than to the ends of the range, and far apart on
/// the drawing. A split at one of them is made at that one: the other is not taken for it, which
/// would put the ends of the pieces off the curve. The pieces keep the parameters of the curve,
/// so each is compared with it parameter by parameter.
#[test]
fn breakatpoint_at_a_knot_does_not_take_a_knot_close_by_for_it() {
    let (knot, close_by) = (1e-29, 1.04e-29);
    let sp = Spline {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, knot, close_by, 1.0, 1.0, 1.0],
        control: [(0.0, 0.0), (0.0, 100.0), (100.0, 100.0), (200.0, 0.0), (300.0, 0.0)].iter().map(|(x, y)| Vec2::new(*x, *y)).collect(),
        ..Spline::default()
    };
    let at = sp.eval(knot);
    let mut s = Session::new();
    let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
    s.execute("breakatpoint", &json!({ "handle": h.hex(), "at": [at.x, at.y] })).unwrap();
    let pieces = splines(&s);
    let [a, b] = pieces.as_slice() else { panic!("expected two splines, got {}", pieces.len()) };
    assert!(ends(a).1.near(at, 1e-6) && ends(b).0.near(at, 1e-6), "the pieces end at {:?} and start at {:?}, not at {at:?}", ends(a).1, ends(b).0);
    for piece in [a, b] {
        let (lo, hi) = piece.domain();
        for t in (0..=40).map(|i| lo + (hi - lo) * f64::from(i) / 40.0) {
            assert!(piece.eval(t).near(sp.eval(t), 1e-6), "at {t:e} a piece is at {:?}, the curve at {:?}", piece.eval(t), sp.eval(t));
        }
    }
}

/// The fit spline the next tests break, and its pieces after `command` ran on it with `params`
/// (the handle is filled in).
fn arch() -> Value {
    json!({ "fit": [[10, 45], [30, 60], [50, 65], [70, 60], [90, 45]] })
}

fn arch_after(command: &str, mut params: Value) -> Vec<Spline> {
    let mut s = Session::new();
    let h = handle(&s.execute("spline", &arch()).unwrap());
    params["handle"] = json!(h.hex());
    s.execute(command, &params).unwrap();
    splines(&s)
}

/// A point that misses a knot by less than counts as a place on the drawing is cut on the knot:
/// the pieces are those of a break at the knot itself, with no sliver of a knot span at an end.
/// A point visibly beside the knot is cut where it is.
#[test]
fn a_break_that_misses_a_knot_by_less_than_a_place_is_made_on_the_knot() {
    let knot = Vec2::new(50.0, 65.0);
    let on_the_knot = arch_after("breakatpoint", json!({ "at": [knot.x, knot.y] }));
    assert_eq!(on_the_knot.len(), 2);
    let a_hair_off = arch_after("breakatpoint", json!({ "at": [knot.x + 1e-9, knot.y + 1e-9] }));
    assert_eq!(a_hair_off, on_the_knot, "a break 1e-9 from the knot");

    let beside = Vec2::new(50.5, 65.0);
    let pieces = arch_after("breakatpoint", json!({ "at": [beside.x, beside.y] }));
    let [a, b] = pieces.as_slice() else { panic!("expected two splines, got {}", pieces.len()) };
    for end in [ends(a).1, ends(b).0] {
        assert!(end.dist(beside) < end.dist(knot), "a break half a unit from the knot is made at {end:?}");
    }
}

/// The two points of a break can come in either order along the curve, and neither has to lie
/// on it: a point off the curve stands for the point of the curve nearest to it.
#[test]
fn break_takes_its_two_points_in_either_order_and_off_the_curve() {
    let in_order = arch_after("break", json!({ "p1": [30, 60], "p2": [70, 60] }));
    assert_eq!(in_order.len(), 2);
    assert_eq!(arch_after("break", json!({ "p1": [70, 60], "p2": [30, 60] })), in_order, "the same two points, the later one first");

    let off = Vec2::new(75.0, 80.0);
    let pieces = arch_after("break", json!({ "p1": [30, 60], "p2": [off.x, off.y] }));
    let [a, b] = pieces.as_slice() else { panic!("expected two splines, got {}", pieces.len()) };
    assert!(ends(a).1.near(Vec2::new(30.0, 60.0), 1e-4), "the first piece ends at {:?}", ends(a).1);
    let mut s = Session::new();
    s.execute("spline", &arch()).unwrap();
    let whole = splines(&s).remove(0);
    let starts = ends(b).0;
    assert!(dist_to(&whole, starts) < 1e-5, "the second piece starts off the curve, at {starts:?}");
    let nearer = whole.tessellate(1e-4).into_iter().find(|q| q.dist(off) < starts.dist(off) - 1e-3);
    assert_eq!(nearer, None, "the second piece starts at {starts:?}, further from {off:?} than the curve comes");
}

/// A closed spline, and a spline with a weight that is not positive, are refused and stay as
/// they were: the first has no ends to keep, the second need not lie within its control points.
#[test]
fn break_refuses_a_closed_spline_and_a_weight_that_is_not_positive() {
    let mut s = Session::new();
    let closed = handle(&s.execute("spline", &json!({ "fit": [[0, 0], [40, 30], [80, 0], [40, -30]], "closed": true })).unwrap());
    let mut weighted = Spline::from_control(vec![Vec2::new(0.0, 100.0), Vec2::new(30.0, 140.0), Vec2::new(60.0, 100.0), Vec2::new(90.0, 140.0)], 3);
    weighted.weights = vec![1.0, 0.0, 1.0, 1.0];
    let (lo, hi) = weighted.domain();
    let on_weighted = weighted.eval(f64::midpoint(lo, hi));
    let weighted = s.add_entity(EntityKind::Spline(weighted)).unwrap();
    let before = splines(&s);
    assert_eq!(before.len(), 2);
    for (h, at) in [(closed, Vec2::new(40.0, 30.0)), (weighted, on_weighted)] {
        for command in [json!({ "handle": h.hex(), "at": [at.x, at.y] }), json!({ "handle": h.hex(), "p1": [at.x, at.y] })] {
            let name = if command.get("at").is_some() { "breakatpoint" } else { "break" };
            let r = s.execute(name, &command);
            assert!(r.is_err_and(|e| e.to_string().contains("Cannot break that object.")), "{name} at {at:?}");
            assert_eq!(splines(&s), before, "{name} at {at:?}");
        }
    }
}

/// A break from one end to the other leaves nothing of the spline, as it leaves nothing of a
/// line; undo brings the spline back.
#[test]
fn a_break_from_end_to_end_removes_the_spline_and_undo_brings_it_back() {
    let mut s = Session::new();
    let h = handle(&s.execute("spline", &arch()).unwrap());
    let orig = splines(&s).remove(0);
    let line = handle(&s.execute("line", &json!({ "points": [[10, 0], [90, 0]] })).unwrap());
    s.execute("break", &json!({ "handle": line.hex(), "p1": [10, 0], "p2": [90, 0] })).unwrap();
    s.execute("break", &json!({ "handle": h.hex(), "p1": [10, 45], "p2": [90, 45] })).unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 0, "the line and the spline are both gone");
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(splines(&s), vec![orig]);
}

/// A knot can lie extremely close to the start of the range. A range end is no cut, so that knot
/// does not get in the way of a break that does not cut near it: from the start to a point (one
/// piece left), from end to end (none left) and at one point far from the knot (two pieces) all
/// go through, as they do with the knot further off.
#[test]
fn a_knot_extremely_close_to_an_end_does_not_refuse_a_break_elsewhere() {
    let pts = [(0.0, 0.0), (50.0, 50.0), (100.0, 50.0), (100.0, 0.0)];
    let (start, inside, end) = ([0, 0], [100, 25], [100, 0]);
    for first_knot in [0.25, 1e-300] {
        for (to, left) in [(inside, 1), (end, 0)] {
            let mut s = Session::new();
            let h = s.add_entity(EntityKind::Spline(linear_spline(pts, [first_knot, 0.5]))).unwrap();
            let r = s.execute("break", &json!({ "handle": h.hex(), "p1": start, "p2": to }));
            assert!(r.is_ok(), "knot {first_knot}, to {to:?}: {r:?}");
            assert_eq!(splines(&s).len(), left, "knot {first_knot}, to {to:?}");
        }
        let mut s = Session::new();
        let h = s.add_entity(EntityKind::Spline(linear_spline(pts, [first_knot, 0.5]))).unwrap();
        s.execute("breakatpoint", &json!({ "handle": h.hex(), "at": inside })).unwrap();
        assert_eq!(splines(&s).len(), 2, "knot {first_knot}, at {inside:?}");
    }
}

fn unclamped_cubic() -> Spline {
    let pts = [(0.0, 0.0), (10.0, 30.0), (20.0, -10.0), (30.0, 30.0), (40.0, 0.0), (50.0, 20.0)];
    Spline { degree: 3, knots: (0..10).map(f64::from).collect(), control: pts.iter().map(|(x, y)| Vec2::new(*x, *y)).collect(), ..Spline::default() }
}

/// A uniform cubic with knots 0 to 9 has the domain [3, 6] and does not start on its first control
/// point. A break a hair inside its start splits off nothing, as it does with clamped knots: it is
/// refused, and no piece of a few nano-units is left. A break in the middle still gives two pieces.
#[test]
fn a_break_just_inside_the_end_of_an_unclamped_spline_is_refused_and_one_in_the_middle_is_not() {
    let sp = unclamped_cubic();
    assert_eq!(sp.domain(), (3.0, 6.0));
    for t in [3.0 + 1e-9, 6.0 - 1e-9] {
        let at = sp.eval(t);
        let mut s = Session::new();
        let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
        let r = s.execute("breakatpoint", &json!({ "handle": h.hex(), "at": [at.x, at.y] }));
        assert!(r.is_err_and(|e| e.to_string().contains("Cannot break that object.")), "at t = {t}");
        assert_eq!(splines(&s), vec![sp.clone()], "at t = {t}");
    }
    let at = sp.eval(4.5);
    let mut s = Session::new();
    let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
    s.execute("breakatpoint", &json!({ "handle": h.hex(), "at": [at.x, at.y] })).unwrap();
    assert_split_keeps_the_curve(&sp, &splines(&s), at);
}

/// An unclamped spline can have knots as close to an end of its range as a clamped one, or all
/// of them close together. None is taken for another: a break away from them goes through, and
/// its pieces lie on the curve.
#[test]
fn an_unclamped_spline_with_very_close_knots_is_broken_on_the_curve() {
    let linear = |step: f64| Spline {
        degree: 1,
        knots: vec![-1.0, 0.0, step, 1.0, 2.0],
        control: [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)].iter().map(|(x, y)| Vec2::new(*x, *y)).collect(),
        ..Spline::default()
    };
    let mut cubic = unclamped_cubic();
    for k in &mut cubic.knots {
        *k *= 0.9e-12;
    }
    let (lo, hi) = cubic.domain();
    let middle = cubic.eval(f64::midpoint(lo, hi));
    for (sp, at) in [(linear(5e-13), Vec2::new(100.0, 50.0)), (linear(1e-300), Vec2::new(100.0, 50.0)), (cubic, middle)] {
        let mut s = Session::new();
        let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
        s.execute("breakatpoint", &json!({ "handle": h.hex(), "at": [at.x, at.y] })).unwrap();
        assert_split_keeps_the_curve(&sp, &splines(&s), at);
    }
}

/// A cut that falls on a span so short in parameter that the knots can't be scaled clear of it
/// can't be made, so the pieces on either side of it can't be measured. The break is then refused
/// and the spline stays as it was, whether it would leave one piece or none. With the knot
/// further off the same breaks go through.
#[test]
fn a_break_whose_removed_stretch_cannot_be_measured_is_refused() {
    let pts = [(0.0, 0.0), (50.0, 50.0), (100.0, 50.0), (100.0, 0.0)];
    let (start, inside, end) = ([0, 0], [100, 25], [100, 0]);
    // A pick on the first span, then a point (one piece left) or the end (none left).
    let picks = [[40, 40], start];
    for (from, to, left) in [(picks[0], inside, 2), (picks[0], end, 1), (start, inside, 1), (start, end, 0)] {
        for (first_knot, short_cut) in [(0.25, false), (1e-300, true)] {
            let mut s = Session::new();
            let sp = linear_spline(pts, [first_knot, 0.5]);
            let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
            let r = s.execute("break", &json!({ "handle": h.hex(), "p1": from, "p2": to }));
            if short_cut && from == picks[0] {
                assert!(r.is_err_and(|e| e.to_string().contains("Cannot break that object.")), "{from:?} to {to:?}");
                assert_eq!(splines(&s), vec![sp], "{from:?} to {to:?}");
            } else {
                assert!(r.is_ok(), "knot {first_knot}, {from:?} to {to:?}: {r:?}");
                assert_eq!(splines(&s).len(), left, "knot {first_knot}, {from:?} to {to:?}");
            }
        }
    }
}

/// Fit data that gives the piece's own curve: rebuilding from it, as every fit-point edit does,
/// changes nothing.
fn assert_fit_gives_the_piece(piece: &Spline) {
    assert!(piece.fit.len() >= 2, "no fit points: {piece:?}");
    let rebuilt = piece.refit(&piece.fit, false);
    for (p, q) in samples(piece).into_iter().zip(samples(&rebuilt)) {
        assert!(p.near(q, 1e-7), "rebuilding from the fit points moves {p:?} to {q:?}");
    }
}

fn split_at(s: &mut Session, h: Handle, at: Vec2) -> (Value, Vec<Spline>) {
    let r = s.execute("breakatpoint", &json!({ "handle": h.hex(), "at": [at.x, at.y] })).unwrap();
    (r, splines(s))
}

/// The drawing's splines after a save and reopen, as DXF and (where the DWG bridge is built) DWG.
fn reopened(s: &Session) -> Vec<(&'static str, Vec<Spline>)> {
    #[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
    cadcraft_io::dwg_worker::allow_in_process();
    let files: &[&str] =
        if cfg!(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))) { &["b.dxf"] } else { &["b.dxf", "b.dwg"] };
    let back = |name: &&'static str| {
        let read = cadcraft_io::read(&cadcraft_io::write(s.doc().unwrap(), name).unwrap(), name).unwrap();
        let splines = read.model.iter().filter_map(|e| match &e.kind {
            EntityKind::Spline(sp) => Some(sp.clone()),
            _ => None,
        });
        (*name, splines.collect())
    };
    files.iter().map(back).collect()
}

const FIT: [[i32; 2]; 5] = [[10, 45], [30, 60], [50, 65], [70, 60], [90, 45]];

#[test]
fn both_pieces_of_a_spline_split_at_a_fit_point_keep_fit_points_that_give_their_curve() {
    let at = Vec2::new(50.0, 65.0);
    // With free ends and with a tangent at an end; at the prompts of both commands.
    for tangent in [Value::Null, json!([1, 3])] {
        for script in ["BREAKATPOINT 30,60 50,65\n", "BR 30,60 F 50,65 50,65\n"] {
            let mut s = Session::new();
            s.execute("spline", &json!({ "fit": FIT, "startTangent": tangent })).unwrap();
            let orig = splines(&s).remove(0);
            s.script(script).unwrap();
            assert!(!s.log.iter().any(|l| l.contains("without fit points")), "{:?}", s.log);
            // As drawn, and saved and read back: a file keeps a piece's fit points and its curve.
            let mut cases = vec![("as drawn", splines(&s))];
            cases.extend(reopened(&s));
            for (how, pieces) in cases {
                assert_split_keeps_the_curve(&orig, &pieces, at);
                pieces.iter().for_each(assert_fit_gives_the_piece);
                assert!(pieces[0].fit.last().zip(pieces[1].fit.first()).is_some_and(|(a, b)| a.near(*b, 1e-9)), "{how}: {pieces:?}");
                // The drawn fit points are all there, the shared one on both pieces.
                assert_eq!(pieces[0].fit.len() + pieces[1].fit.len(), orig.fit.len() + 1, "{how}");
            }
        }
    }
}

#[test]
fn a_split_between_fit_points_keeps_them_only_on_a_piece_they_give_and_says_so() {
    // In the first span (the first piece is one span, which its ends and end tangents give) and in
    // the second (neither piece's chord lengths fit its parameters).
    for (span, kept) in [(0, vec![true, false]), (1, vec![false, false])] {
        let mut s = Session::new();
        let h = handle(&s.execute("spline", &json!({ "fit": FIT })).unwrap());
        let orig = splines(&s).remove(0);
        let at = orig.eval(0.4 * orig.knots[span + 3] + 0.6 * orig.knots[span + 4]);
        let (r, pieces) = split_at(&mut s, h, at);
        assert_split_keeps_the_curve(&orig, &pieces, at);
        assert_eq!(pieces.iter().map(|p| !p.fit.is_empty()).collect::<Vec<_>>(), kept, "span {span}");
        pieces.iter().filter(|p| !p.fit.is_empty()).for_each(assert_fit_gives_the_piece);
        let without: Vec<&Value> = r["handles"].as_array().unwrap().iter().zip(&kept).filter(|(_, k)| !**k).map(|(h, _)| h).collect();
        assert_eq!(r["withoutFitPoints"].as_array().unwrap().iter().collect::<Vec<_>>(), without, "{r}");
        assert!(s.log.iter().any(|l| l.contains("without fit points")), "{:?}", s.log);
    }
}

#[test]
fn a_spline_edited_away_from_its_fit_points_hands_none_to_its_pieces() {
    let mut s = Session::new();
    let mut sp = Spline::from_fit_points(&FIT.map(|[x, y]| Vec2::new(f64::from(x), f64::from(y))));
    sp.control[2].y += 5.0;
    let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
    // In the first span, where the piece's ends and end tangents alone would give its curve.
    let at = sp.eval(0.5 * (sp.knots[3] + sp.knots[4]));
    let (r, pieces) = split_at(&mut s, h, at);
    assert_split_keeps_the_curve(&sp, &pieces, at);
    assert!(pieces.iter().all(|p| p.fit.is_empty()), "{pieces:?}");
    assert_eq!(r["withoutFitPoints"], r["handles"], "{r}");
}

#[test]
fn a_corner_goes_to_the_pieces_of_a_split_once_whatever_the_spacing() {
    // A fit point given twice is a corner of the curve.
    let fit = [(0.0, 0.0), (10.0, 10.0), (50.0, 0.0), (50.0, 0.0), (60.0, 20.0)].map(|(x, y)| Vec2::new(x, y));
    let same = |a: &[Vec2], b: &[Vec2]| a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.near(*q, 1e-9));
    for knots in [KnotParam::Chord, KnotParam::SqrtChord, KnotParam::Uniform] {
        let sp = Spline::fit_with(&fit, false, FitOptions { knots, ..FitOptions::default() });
        // Split at the corner: each piece ends on it, with no repeat of it.
        let mut s = Session::new();
        let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
        let (_, pieces) = split_at(&mut s, h, fit[2]);
        assert_split_keeps_the_curve(&sp, &pieces, fit[2]);
        pieces.iter().for_each(assert_fit_gives_the_piece);
        assert!(same(&pieces[0].fit, &fit[..3]) && same(&pieces[1].fit, &fit[3..]), "{knots:?}: {pieces:?}");
    }
    // Split elsewhere: the piece that holds the corner keeps it a corner.
    let sp = Spline::fit_with(&fit, false, FitOptions::default());
    let mut s = Session::new();
    let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
    let (_, pieces) = split_at(&mut s, h, fit[1]);
    assert_split_keeps_the_curve(&sp, &pieces, fit[1]);
    pieces.iter().for_each(assert_fit_gives_the_piece);
    assert!(same(&pieces[0].fit, &fit[..2]) && same(&pieces[1].fit, &fit[1..]), "{pieces:?}");
}

#[test]
fn a_two_point_piece_of_a_square_root_or_uniform_spline_gives_its_curve_after_a_save() {
    // Two fit points say nothing of their spacing, so a reader takes it for chord length. With a
    // tangent at both ends that is the same curve.
    let fit = FIT.map(|[x, y]| Vec2::new(f64::from(x), f64::from(y)));
    for knots in [KnotParam::SqrtChord, KnotParam::Uniform] {
        let sp = Spline::fit_with(&fit, false, FitOptions { knots, start_tangent: Some(Vec2::new(1.0, 3.0)), ..FitOptions::default() });
        let mut s = Session::new();
        let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
        let at = sp.eval(0.5 * (sp.knots[3] + sp.knots[4]));
        let (_, pieces) = split_at(&mut s, h, at);
        assert_eq!(pieces[0].fit.len(), 2, "{knots:?}: {pieces:?}");
        for (how, back) in reopened(&s) {
            assert_split_keeps_the_curve(&sp, &back, at);
            assert_eq!(back[0].fit.len(), 2, "{knots:?} {how}: {back:?}");
            assert_fit_gives_the_piece(&back[0]);
        }
    }
}

#[test]
fn fit_points_kept_on_a_piece_give_it_to_a_billionth_of_the_spline_at_its_ends_too() {
    // A straight spline one unit long whose first control point was moved a little off its fit
    // point: the fit points no longer give the curve by that much, most of it at the start. From
    // too little to matter, where the pieces keep them, to plainly off, where they don't.
    let mut kept = 0;
    for off in [1.0e-11, 1.0e-10, 0.3e-9, 0.9e-9, 1.2e-9, 1.5e-9, 3.0e-9, 1.0e-8] {
        let mut sp = Spline::from_fit_points(&[Vec2::ZERO, Vec2::X]);
        sp.control[0].y = off;
        let mut s = Session::new();
        let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
        let (lo, hi) = sp.domain();
        let (_, pieces) = split_at(&mut s, h, sp.eval(0.5 * (lo + hi)));
        for piece in pieces.iter().filter(|p| !p.fit.is_empty()) {
            let rebuilt = piece.refit(&piece.fit, false);
            let moved = samples(piece).into_iter().zip(samples(&rebuilt)).map(|(p, q)| p.dist(q)).fold(0.0, f64::max);
            assert!(moved <= 1e-9, "moved off by {off}: rebuilding from the kept fit points moves the piece by {moved}");
            kept += 1;
        }
    }
    assert!(kept > 0, "no piece kept fit points, so nothing was checked");
}

#[test]
fn a_fit_point_near_an_uncut_end_stays_on_the_piece_whatever_the_size_of_the_spline() {
    // The second fit point is 1.4 from the first, and the spline is 2e10 long: a billionth of it
    // is more than that, but it is not the cut and not the end.
    let fit = [(0.0, 0.0), (1.0, 1.0), (1e10, 0.0), (2e10, 0.0)].map(|(x, y)| Vec2::new(x, y));
    let sp = Spline::fit_with(&fit, false, FitOptions::default());
    let mut s = Session::new();
    let h = s.add_entity(EntityKind::Spline(sp)).unwrap();
    let (_, pieces) = split_at(&mut s, h, fit[2]);
    assert_eq!(pieces[0].fit.len(), 3, "{pieces:?}");
    assert!(pieces[0].fit.iter().any(|p| p.near(fit[1], 1e-9)), "{pieces:?}");
}

#[test]
fn a_two_point_piece_with_a_tangent_at_one_end_only_gives_its_curve_after_a_save() {
    // Cut in the first span, the first piece has a free start and the cut's tangent; cut in the
    // last, the last piece has the cut's tangent and a free end. Chord-length spacing, which a
    // reader takes a two-point spline for, so the reopened piece is the same curve.
    let fit = FIT.map(|[x, y]| Vec2::new(f64::from(x), f64::from(y)));
    let sp = Spline::fit_with(&fit, false, FitOptions::default());
    for (span, piece) in [(0, 0), (sp.control.len() - 4, 1)] {
        let mut s = Session::new();
        let h = s.add_entity(EntityKind::Spline(sp.clone())).unwrap();
        let at = sp.eval(0.4 * sp.knots[span + 3] + 0.6 * sp.knots[span + 4]);
        let (_, pieces) = split_at(&mut s, h, at);
        assert_eq!(pieces[piece].fit.len(), 2, "span {span}: {pieces:?}");
        assert_fit_gives_the_piece(&pieces[piece]);
        for (how, back) in reopened(&s) {
            assert_split_keeps_the_curve(&sp, &back, at);
            assert_eq!(back[piece].fit.len(), 2, "span {span} {how}: {back:?}");
            assert_fit_gives_the_piece(&back[piece]);
        }
    }
}
