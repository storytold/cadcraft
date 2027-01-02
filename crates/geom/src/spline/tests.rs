use super::*;

/// `basis` before it evaluated on the stack, kept as the reference.
#[expect(
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "Spline indices are bounded by slice lengths, and max(0) makes the converted index nonnegative."
)]
fn basis_ref(span: usize, u: f64, p: usize, knots: &[f64]) -> Vec<f64> {
    let mut n = vec![0.0; p + 1];
    let mut left = vec![0.0; p + 1];
    let mut right = vec![0.0; p + 1];
    n[0] = 1.0;
    for j in 1..=p {
        let k = |i: isize| knots.get(i.max(0) as usize).copied().unwrap_or(0.0);
        left[j] = u - k(span as isize + 1 - j as isize);
        right[j] = k(span as isize + j as isize) - u;
        let mut saved = 0.0;
        for r in 0..j {
            let den = right[r + 1] + left[j - r];
            let tmp = if den.abs() > 1e-300 { n[r] / den } else { 0.0 };
            n[r] = saved + right[r + 1] * tmp;
            saved = left[j - r] * tmp;
        }
        n[j] = saved;
    }
    n
}

/// `eval` before it evaluated on the stack, kept as the reference.
#[expect(clippy::many_single_char_names, reason = "The reference implementation keeps the NURBS equation notation used by the algorithm under test.")]
fn eval_ref(s: &Spline, t: f64) -> Vec2 {
    let n = s.control.len() - 1;
    let (lo, hi) = s.domain();
    let t = t.clamp(lo, hi);
    let span = find_span(n, s.degree, t, &s.knots);
    let b = basis_ref(span, t, s.degree, &s.knots);
    let mut p = Vec2::ZERO;
    let mut wsum = 0.0;
    for (k, nb) in b.iter().enumerate() {
        let idx = span + k - s.degree;
        let w = if s.weights.is_empty() { 1.0 } else { s.weights[idx] };
        p += s.control[idx] * (nb * w);
        wsum += nb * w;
    }
    if wsum.abs() > 1e-300 { p / wsum } else { p }
}

/// Deterministic pseudo-random numbers in `0..1`.
#[expect(clippy::cast_precision_loss, reason = "The generator keeps exactly 53 random bits, and 2^53 is exactly representable as f64.")]
fn noise(seed: &mut u64) -> f64 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    (*seed >> 11) as f64 / (1u64 << 53) as f64
}

/// Splines of degree 1..=11 over 14 control points: clamped and unclamped (uniform) knots,
/// unit and random weights.
#[expect(
    clippy::cast_precision_loss,
    reason = "The test uses 14 control points and degrees through 11, so every knot index is exactly representable as f64."
)]
fn samples() -> Vec<Spline> {
    let mut seed = 7;
    let mut out = Vec::new();
    for degree in 1..=11 {
        let control: Vec<Vec2> = (0..14).map(|i| Vec2::new(f64::from(i) * 3.0 + noise(&mut seed), 10.0 * noise(&mut seed) - 5.0)).collect();
        let weights: Vec<f64> = (0..14).map(|_| 0.5 + 1.5 * noise(&mut seed)).collect();
        let clamped = Spline::from_control(control.clone(), degree);
        let uniform = Spline { knots: (0..=(control.len() + degree)).map(|i| i as f64 * 0.25).collect(), ..clamped.clone() };
        for base in [clamped, uniform] {
            out.push(Spline { weights: weights.clone(), ..base.clone() });
            out.push(base);
        }
    }
    out
}

#[test]
fn stack_basis_matches_the_heap_basis_bit_for_bit() {
    for s in samples() {
        assert!(s.is_valid());
        let (lo, hi) = s.domain();
        for i in -20..=1020 {
            let t = lo + (hi - lo) * f64::from(i) / 1000.0;
            let got = s.eval(t);
            let want = eval_ref(&s, t);
            assert_eq!((got.x.to_bits(), got.y.to_bits()), (want.x.to_bits(), want.y.to_bits()), "degree {} at {t}: {got:?} vs {want:?}", s.degree);
            let span = find_span(s.control.len() - 1, s.degree, t.clamp(lo, hi), &s.knots);
            let b = basis(span, t.clamp(lo, hi), s.degree, &s.knots);
            let r = basis_ref(span, t.clamp(lo, hi), s.degree, &s.knots);
            assert!(b.iter().zip(&r).all(|(a, b)| a.to_bits() == b.to_bits()) && b.len() == r.len(), "degree {}", s.degree);
        }
    }
}

#[test]
fn extra_end_knots_do_not_pull_the_spline_to_the_origin() {
    let end = Vec2::new(50.0, 10.0);
    let mut s = Spline::from_control(vec![Vec2::new(10.0, 10.0), Vec2::new(20.0, 30.0), Vec2::new(40.0, 30.0), end], 2);
    // Each extra knot leaves one more control point with no span on which to contribute.
    for _ in 0..2 {
        s.knots.push(1.0);
        s.control.push(Vec2::new(60.0, 40.0));
        assert!(s.eval(1.0).near(end, 1e-9));
        assert!(s.tessellate(0.01).last().unwrap().near(end, 1e-9));
        assert!(s.tessellate_spans(0.01).last().unwrap().near(end, 1e-9));
        assert!(!s.bounds().contains(Vec2::ZERO));
    }
}

#[test]
fn an_empty_last_span_keeps_the_unclamped_endpoint_and_tangent() {
    // The domain ends at 1, where the last two active controls contribute equally.
    let a = Vec2::new(10.0, 6.0);
    let b = Vec2::new(14.0, 12.0);
    let s = Spline {
        degree: 3,
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        control: vec![Vec2::new(1.0, 1.0), Vec2::new(4.0, 3.0), a, b, Vec2::new(40.0, 50.0)],
        ..Spline::default()
    };
    assert!(s.eval(1.0).near((a + b) * 0.5, 1e-9));
    assert!(s.derivative(1.0).near((b - a) * 1.5, 1e-9));
}

#[test]
fn basis_into_needs_room_for_every_function() {
    let knots = clamped_uniform_knots(6, 3);
    let (mut n, mut left, mut right) = ([0.5; 3], [0.0; 4], [0.0; 4]);
    basis_into(3, 0.5, 3, &knots, &mut n, &mut left, &mut right);
    assert_eq!(n.map(f64::to_bits), [0.5; 3].map(f64::to_bits));
}

/// A cubic through 300 points of a sine wave, open or closed.
fn wiggly(closed: bool) -> Spline {
    let fit: Vec<Vec2> = (0..300)
        .map(|i| {
            let x = f64::from(i) / 299.0;
            Vec2::new(x * 100.0, 10.0 * (x * 60.0).sin())
        })
        .collect();
    Spline::from_fit(&fit, closed)
}

/// The box from 4000 evaluations, which `bounds` approximates.
fn fine_box(s: &Spline) -> Bounds2 {
    uniform_box(s, MAX_SAMPLES)
}

/// The box of `n + 1` samples evenly spaced in parameter over the domain, as `bounds` sampled
/// before it spread its samples over the knot spans.
#[expect(clippy::cast_precision_loss, reason = "Test grids are capped at MAX_SAMPLES (4000), so sample indices are exactly representable as f64.")]
fn uniform_box(s: &Spline, n: usize) -> Bounds2 {
    let (lo, hi) = s.domain();
    Bounds2::from_points((0..=n).map(|i| s.eval(lo + (hi - lo) * i as f64 / n as f64)))
}

/// A degree-2 spline whose fourth control point, the only one off the x axis, is supported
/// on the single knot span [0.5003, 0.5004) (double knots either side): the curve is flat
/// except for a peak of 50 at t = 0.50035, inside a span of width 1e-4 that no point of a
/// uniform grid of up to 4000 hits (0.50025 and 0.5005 are the nearest).
fn narrow_span() -> Spline {
    let control = (0..7).map(|i| Vec2::new(f64::from(i), if i == 3 { 100.0 } else { 0.0 })).collect();
    Spline { degree: 2, knots: vec![0.0, 0.0, 0.0, 0.5003, 0.5003, 0.5004, 0.5004, 1.0, 1.0, 1.0], control, ..Spline::default() }
}

/// A span held to the floor samples its peak off the grid: the sag stays under 1% of the
/// spline's size, which is what `bounds` promises for it.
#[test]
fn an_off_grid_peak_in_a_narrow_span_is_within_a_percent() {
    let mut s = narrow_span();
    // y(s) = 200 s (1 - s) + 30 s² on the narrow span: its maximum is at s = 10 / 17, between
    // the samples of an eight-segment grid.
    s.control[4].y = 30.0;
    assert!(s.is_valid());
    let (a, b) = (0.5003, 0.5004);
    let peak = (0..=10_000).map(|i| s.eval(a + (b - a) * f64::from(i) / 10_000.0)).fold(Vec2::ZERO, |m, p| if p.y > m.y { p } else { m });
    assert!(peak.y > 58.0 && peak.y < 59.0, "{peak:?}");
    let hull = Bounds2::from_points(s.control.iter().copied());
    let diag = hull.min.dist(hull.max);
    let got = s.bounds();
    assert!(got.max.y <= peak.y + 1e-9 * diag && got.max.y >= peak.y - 1e-2 * diag, "{got:?} vs peak {peak:?}");
    // Four segments, the floor before, missed it by more than that.
    let four = (0..=4).map(|i| s.eval(a + (b - a) * f64::from(i) / 4.0)).fold(f64::MIN, |m, p| m.max(p.y));
    assert!(four < peak.y - 1e-2 * diag, "{four} vs {peak:?}");
}

#[test]
fn bounds_see_an_extreme_inside_a_narrow_knot_span() {
    let s = narrow_span();
    assert!(s.is_valid());
    let (a, b) = (0.5003, 0.5004);
    let peak = (0..=1000).map(|i| s.eval(a + (b - a) * f64::from(i) / 1000.0)).fold(Vec2::ZERO, |m, p| if p.y > m.y { p } else { m });
    assert!((peak.x - 3.0).abs() < 1e-9 && (peak.y - 50.0).abs() < 1e-9, "{peak:?}");
    let hull = Bounds2::from_points(s.control.iter().copied());
    let diag = hull.min.dist(hull.max);
    // One uniform grid, at the count `bounds` used to take or at the cap, steps over the span
    // and sees only the flat parts of the curve.
    let old = s.segments_for(s.polygon_length() / (diag * 1e-3)).max((s.control.len() - s.degree) * 4).min(MAX_SAMPLES);
    for n in [old, MAX_SAMPLES] {
        let grid = uniform_box(&s, n);
        assert!(grid.max.y < 1e-9 && !grid.contains(peak), "{n} segments: {grid:?}");
    }
    let got = s.bounds();
    assert!(got.expand(1e-9 * diag).contains(peak), "{got:?} misses {peak:?}");
    assert!((got.max.y - peak.y).abs() <= 1e-9 * diag, "{got:?}");
}

#[test]
#[expect(clippy::cast_precision_loss, reason = "The test grids contain 1502 or 2502 points, so all sample indices are exact as f64.")]
fn bounds_keep_their_cap_over_many_spans() {
    // 1500 spans: eight per span would pass the cap, so two; 2500 spans: more than the cap
    // allows two for, so the control box, which contains the curve. A smooth curve stays
    // within the margin either way.
    for n in [1502, 2502] {
        let control: Vec<Vec2> = (0..n).map(|i| Vec2::from_angle(i as f64 / n as f64 * std::f64::consts::TAU) * 50.0).collect();
        let hull = Bounds2::from_points(control.iter().copied());
        let s = Spline::from_control(control, 2);
        let (b, want) = (s.bounds(), fine_box(&s));
        if n > MAX_SAMPLES / 2 {
            assert_eq!(b, hull, "{n} control points");
            assert!(b.contains(want.min) && b.contains(want.max), "{b:?} vs {want:?}");
        }
        let diag = want.min.dist(want.max);
        let err =
            [b.min.x - want.min.x, b.min.y - want.min.y, b.max.x - want.max.x, b.max.y - want.max.y].into_iter().map(f64::abs).fold(0.0, f64::max);
        assert!(err <= 1e-3 * diag, "{n} control points: {b:?} vs {want:?}");
    }
}

#[test]
fn bounds_keep_their_cap_over_huge_knot_spans() {
    // Knots a hostile edit can produce (lengthening by 1e308): a span's count must not
    // overflow into a boundless loop or a sum that panics.
    let control = vec![Vec2::ZERO, Vec2::new(1.0, 2.0), Vec2::new(3.0, 0.0), Vec2::new(4.0, 1.0)];
    for knots in [
        vec![0.0, 0.0, 0.0, 1e308, 1.5e308, 1.5e308, 1.5e308],
        vec![0.0, 0.0, 0.0, f64::MAX, f64::MAX, f64::MAX, f64::MAX],
        vec![-1e308, -1e308, -1e308, 0.0, 1e308, 1e308, 1e308],
    ] {
        let s = Spline { knots, ..Spline::from_control(control.clone(), 2) };
        assert!(s.is_valid());
        let b = s.bounds();
        assert!(b.is_empty() || Bounds2::from_points(control.iter().copied()).expand(1e-9).contains_box(&b), "{b:?}");
    }
}

#[test]
fn tessellate_spans_measures_narrow_knot_spans() {
    // A degree-1 spline is its control polygon: the triangle (0,0) (1,0) (0,1), though two of its
    // three spans are a billionth of the domain. One grid over the domain steps over them and
    // sees no area; spread over the spans, the corners are there.
    let control = vec![Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::ZERO];
    let s = Spline { degree: 1, knots: vec![0.0, 0.0, 1e-9, 2e-9, 1.0, 1.0], control, ..Spline::default() };
    assert!(s.is_valid());
    assert!((crate::shoelace(&s.tessellate(1e-3)).abs() - 0.5).abs() < 1e-6);
    let pts = s.tessellate_spans(1e-3);
    assert!(pts.iter().any(|p| p.near(Vec2::new(1.0, 0.0), 1e-12)), "{pts:?}");
    assert!((crate::shoelace(&pts).abs() - 0.5).abs() < 1e-12);
    // An ordinary spline measures as `tessellate` does, within the sampling's sag.
    let w = wiggly(false);
    let (a, b) = (crate::shoelace(&w.tessellate(1e-4)), crate::shoelace(&w.tessellate_spans(1e-4)));
    assert!((a - b).abs() <= 1e-4 * a.abs().max(1.0), "{a} {b}");
}

/// The square (0,0) (100,0) (100,100) (0,100) as a degree-1 spline: `edge` spans of width 1
/// along the bottom, then two spans a millionth wide up the right side and across the top.
fn square_with_narrow_spans(edge: usize) -> Spline {
    let mut control: Vec<Vec2> = (0..=edge).map(|i| Vec2::new(100.0 * i as f64 / edge as f64, 0.0)).collect();
    control.extend([Vec2::new(100.0, 100.0), Vec2::new(0.0, 100.0)]);
    let end = edge as f64;
    let mut knots: Vec<f64> = (0..=edge).map(|i| i as f64).collect();
    knots.insert(0, 0.0);
    knots.extend([end + 1e-6, end + 2e-6, end + 2e-6]);
    Spline { degree: 1, knots, control, ..Spline::default() }
}

#[test]
fn tessellate_spans_covers_every_span_however_many() {
    // A degree-1 spline's spans are straight: one segment each, its control points, however many
    // there are. The narrow spans are measured, not stepped over by a grid.
    for edge in [3000, MAX_SAMPLES + 500] {
        let s = square_with_narrow_spans(edge);
        assert!(s.is_valid());
        let pts = s.tessellate_spans(1e-9);
        assert_eq!(pts.len(), s.control.len());
        assert!(pts.iter().zip(&s.control).all(|(p, c)| p.near(*c, 1e-9)));
        assert!((crate::shoelace(&pts).abs() - 1e4).abs() < 1e-6, "{}", crate::shoelace(&pts));
    }
    let s = square_with_narrow_spans(MAX_SAMPLES + 500);
    assert!(crate::shoelace(&s.samples(MAX_SAMPLES).collect::<Vec<_>>()).abs() < 0.6e4);
}

#[test]
fn tessellate_spans_samples_where_the_curve_bends() {
    // A quadratic spline along the x-axis but for one control point 1000 above it: three spans
    // bend, and the area under them is 1750/3 (a fine grid gives 583.3333334). Their chords alone
    // would give 750. Below the sample cap and past it, the straight spans keep one segment each
    // (their samples are the only ones on the axis but the curve's end) and the bent spans take
    // all the rest.
    for edge in [40, MAX_SAMPLES + 500] {
        let mut control: Vec<Vec2> = (0..=edge).map(|i| Vec2::new(i as f64, 0.0)).collect();
        control.extend([Vec2::new(edge as f64 + 0.5, 1000.0), Vec2::new(edge as f64 + 1.0, 0.0), Vec2::new(edge as f64 + 2.0, 0.0)]);
        let s = Spline::from_control(control, 2);
        let pts = s.tessellate_spans(1e-9);
        let area = crate::shoelace(&pts).abs();
        assert!((area - 1750.0 / 3.0).abs() < 1e-6 * area, "{edge}: {area}");
        assert_eq!(pts.iter().filter(|p| p.y == 0.0).count(), edge + 1, "{edge}");
        assert_eq!(pts.len(), s.control.len() - 2 + s.sample_count(1e-9) + 1, "{edge}");
    }
}

#[test]
fn span_bend_bounds_the_area_off_the_chord() {
    let mut s = Spline::from_control(vec![Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(3.0, 0.0), Vec2::new(4.0, 2.0)], 2);
    // Collinear control points: a straight span.
    assert_eq!(s.span_bend(0), 0.0);
    // (1,0) (3,0) (4,2): twice their triangle's area.
    assert!((s.span_bend(1) - 4.0).abs() < 1e-12, "{}", s.span_bend(1));
    // A weight that isn't positive: the polygon's length squared.
    s.weights = vec![1.0, -0.5, 1.0, 1.0];
    assert!((s.span_bend(0) - 9.0).abs() < 1e-12, "{}", s.span_bend(0));
}

/// A control point past the end of the weights has weight 1, so a weight list that stops early
/// describes the same curve as the full one, and is measured with the same points.
#[test]
fn tessellate_spans_takes_a_short_weight_list_as_the_full_one() {
    // Six quadratic spans that meet with double knots; the first has a negative weight.
    let mut knots = vec![0.0; 3];
    knots.extend((1..6).flat_map(|i| [f64::from(i); 2]));
    knots.extend([6.0; 3]);
    let height = |i: i32| if i % 2 == 0 { 0.0 } else { 1.0 };
    let control: Vec<Vec2> = (0..13).map(|i| Vec2::new(f64::from(i), height(i))).collect();
    let short = Spline { degree: 2, knots, control, weights: vec![1.0, -0.9], ..Spline::default() };
    let mut weights = vec![1.0; short.control.len()];
    weights[1] = -0.9;
    let full = Spline { weights, ..short.clone() };
    assert_eq!(short.eval(0.5), full.eval(0.5), "the same curve");
    assert_eq!(short.tessellate_spans(1e-3), full.tessellate_spans(1e-3));
}

fn scaled(s: &Spline, k: f64) -> Spline {
    Spline { control: s.control.iter().map(|c| *c * k).collect(), fit: s.fit.iter().map(|c| *c * k).collect(), ..s.clone() }
}

#[test]
fn bounds_stay_within_a_small_margin_of_the_finely_sampled_box() {
    let mut all = samples();
    all.push(wiggly(false));
    all.push(wiggly(true));
    all.push(Spline::from_fit_points_closed(&[Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]));
    for s in all {
        // Whatever the drawing's units: the same relative margin at any scale, including
        // splines far smaller than any absolute tolerance floor.
        for k in [1e-12, 1e-9, 1e-6, 1.0, 1e6] {
            let s = scaled(&s, k);
            let (b, want) = (s.bounds(), fine_box(&s));
            let diag = want.min.dist(want.max);
            let err = [b.min.x - want.min.x, b.min.y - want.min.y, b.max.x - want.max.x, b.max.y - want.max.y]
                .into_iter()
                .map(f64::abs)
                .fold(0.0, f64::max);
            assert!(err <= 1e-3 * diag, "degree {} with {} control points at scale {k}: {b:?} vs {want:?}", s.degree, s.control.len());
            // The curve lies in its control points' convex hull (positive weights), up to rounding.
            assert!(Bounds2::from_points(s.control.iter().copied()).expand(1e-9 * diag).contains_box(&b), "degree {} at scale {k}", s.degree);
        }
    }
}

/// A negative weight voids the convex hull property: a degree-1 spline is then not its
/// control polygon, so it is sampled like any other.
#[test]
fn a_degree_one_spline_with_a_negative_weight_is_sampled() {
    let mut s = Spline::from_control(vec![Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.0)], 1);
    s.weights = vec![1.0, -0.5];
    assert!(s.is_valid());
    let far = s.eval(0.75);
    assert!((far.x - 4.0).abs() < 1e-9, "{far:?}");
    let b = s.bounds();
    assert!(b.contains(far), "{b:?} misses {far:?}");
    s.weights = vec![1.0, 0.5];
    assert_eq!(s.bounds(), Bounds2::new(Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.0)));
}

/// Zero weights evaluate to the origin, so a spline whose control points coincide is not its
/// control box either; it is sampled.
#[test]
fn zero_weights_are_sampled_not_boxed() {
    let mut s = Spline::from_control(vec![Vec2::new(3.0, 4.0); 2], 1);
    s.weights = vec![0.0, 0.0];
    assert!(s.is_valid());
    assert_eq!(s.eval(0.5), Vec2::ZERO);
    let b = s.bounds();
    assert!(b.contains(Vec2::ZERO), "{b:?}");
}

#[test]
fn degenerate_splines_get_their_control_box() {
    let point = Spline::from_control(vec![Vec2::new(3.0, 4.0); 4], 3);
    assert_eq!(point.bounds(), Bounds2::new(Vec2::new(3.0, 4.0), Vec2::new(3.0, 4.0)));
    let invalid = Spline { knots: vec![0.0; 3], ..Spline::from_control(vec![Vec2::ZERO, Vec2::new(1.0, 2.0), Vec2::new(5.0, -1.0)], 2) };
    assert!(!invalid.is_valid());
    assert_eq!(invalid.bounds(), Bounds2::new(Vec2::new(0.0, -1.0), Vec2::new(5.0, 2.0)));
    let hostile = Spline::from_control(vec![Vec2::new(f64::NAN, 0.0), Vec2::new(1.0, f64::INFINITY), Vec2::new(2.0, 2.0)], 2);
    assert_eq!(hostile.bounds(), Bounds2::new(Vec2::new(2.0, 2.0), Vec2::new(2.0, 2.0)));
    // A non-finite control point among finite ones poisons every sample: the box of the
    // finite control points, not the empty box.
    for bad in [Vec2::new(f64::NAN, 5.0), Vec2::new(5.0, f64::NAN), Vec2::new(f64::INFINITY, 5.0), Vec2::new(5.0, f64::NEG_INFINITY)] {
        let s = Spline::from_control(vec![Vec2::ZERO, bad, Vec2::new(10.0, 10.0), Vec2::new(20.0, 0.0)], 3);
        assert!(s.is_valid());
        assert_eq!(s.bounds(), Bounds2::new(Vec2::ZERO, Vec2::new(20.0, 10.0)), "{bad:?}");
    }
    // A non-finite weight poisons the samples the same way.
    for bad in [f64::NAN, f64::INFINITY] {
        let mut s = Spline::from_control(vec![Vec2::ZERO, Vec2::new(5.0, 5.0), Vec2::new(10.0, 10.0), Vec2::new(20.0, 0.0)], 3);
        s.weights = vec![1.0, bad, 1.0, 1.0];
        assert!(s.is_valid());
        assert_eq!(s.bounds(), Bounds2::new(Vec2::ZERO, Vec2::new(20.0, 10.0)), "weight {bad:?}");
    }
    assert!(Spline::default().bounds().is_empty());
}

#[test]
fn a_huge_degree_spline_is_invalid_and_cheap_to_tessellate() {
    // A HATCH/DXF spline edge can declare a very high degree with matching knots. Such a
    // spline is treated as invalid, so eval/tessellate fall back to the control polygon
    // instead of doing O(degree^2) work per sample (CWE-407, rows 18/28).
    let degree = 50_000usize;
    let control = vec![Vec2::ZERO; degree + 2];
    let knots = clamped_uniform_knots(control.len(), degree);
    let s = Spline { degree, knots, control: control.clone(), ..Spline::default() };
    assert!(!s.is_valid(), "a degree-{degree} spline must be rejected as invalid");
    // Returns the control polygon rather than sampling, so this is fast.
    assert_eq!(s.tessellate(1e-3).len(), control.len());
}

#[test]
fn rational_splines_need_one_weight_per_control_point() {
    let control = vec![Vec2::ZERO, Vec2::new(1.0, 1.0)];
    let spline = Spline::from_control(control, 1);

    assert!(spline.is_valid());
    assert!(Spline { weights: vec![1.0, 2.0], ..spline.clone() }.is_valid());
    assert!(!Spline { weights: vec![1.0], ..spline }.is_valid());
}

#[test]
fn a_normal_low_degree_spline_is_valid() {
    let s = Spline::from_control(vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(2.0, 0.0), Vec2::new(3.0, 1.0)], 3);
    assert!(s.is_valid());
    assert!(s.tessellate(1e-3).len() > 4);
}

thread_local! {
    /// While set, `solve` runs `solve_dense` (this thread only, so parallel tests do not mix).
    pub(super) static DENSE_ORACLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `solve` before it was limited to the matrix band, kept as the reference.
#[allow(clippy::needless_range_loop)]
pub(super) fn solve_dense(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for c in 0..n {
        let piv = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[piv][c].abs() < 1e-14 {
            return None;
        }
        a.swap(c, piv);
        b.swap(c, piv);
        for r in c + 1..n {
            let f = a[r][c] / a[c][c];
            if f != 0.0 {
                for k in c..n {
                    a[r][k] -= f * a[c][k];
                }
                b[r] -= f * b[c];
            }
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let s: f64 = (r + 1..n).map(|k| a[r][k] * x[k]).sum();
        x[r] = (b[r] - s) / a[r][r];
    }
    Some(x)
}

fn bits(v: &[f64]) -> Vec<u64> {
    v.iter().map(|x| x.to_bits()).collect()
}

fn bits2(v: &[Vec2]) -> Vec<u64> {
    v.iter().flat_map(|p| [p.x.to_bits(), p.y.to_bits()]).collect()
}

/// Both solvers on one system: `None` together, or the same bits.
fn assert_same_solution(a: &[Vec<f64>], b: &[f64], what: &str) {
    let old = solve_dense(a.to_vec(), b.to_vec());
    let new = solve(a.to_vec(), b.to_vec());
    assert_eq!(old.as_deref().map(bits), new.as_deref().map(bits), "{what}");
}

/// A random matrix with `kl` sub- and `ku` super-diagonals (some entries exactly zero).
fn banded(n: usize, kl: usize, ku: usize, seed: &mut u64) -> Vec<Vec<f64>> {
    let mut a = vec![vec![0.0; n]; n];
    for (r, row) in a.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            if c + kl >= r && c <= r + ku && noise(seed) > 0.15 {
                *v = noise(seed) * 4.0 - 2.0;
            }
        }
    }
    a
}

#[test]
fn banded_solve_matches_the_dense_sweep_bit_for_bit() {
    let mut seed = 0x5eed_u64;
    for n in [1, 2, 3, 4, 5, 8, 17, 40, 120] {
        for (kl, ku) in [(0, 0), (1, 0), (0, 2), (1, 1), (3, 3), (2, 5), (n, n)] {
            for _ in 0..6 {
                let a = banded(n, kl, ku, &mut seed);
                // Right-hand sides with zeros of both signs make the zero-sign cases reachable.
                let b: Vec<f64> = (0..n)
                    .map(|i| [noise(&mut seed) * 9.0 - 4.0, 0.0, -0.0][(noise(&mut seed) * 3.0) as usize % 3] * (i % 4 != 0) as u8 as f64)
                    .collect();
                assert_same_solution(&a, &b, &format!("n={n} kl={kl} ku={ku}"));
                assert_same_solution(&a, &vec![0.0; n], &format!("zero rhs n={n} kl={kl} ku={ku}"));
                assert_same_solution(&a, &vec![-0.0; n], &format!("negative-zero rhs n={n} kl={kl} ku={ku}"));
            }
        }
    }
}

/// A 20 × 12 rectangle as one closed cubic with triple internal knots at irrational
/// parameters (#2055): every corner is a C0 knot no uniform parameter grid hits.
fn rectangle(scale: f64) -> Spline {
    let (a, b, c) = (2f64.sqrt() / 100.0, 3f64.sqrt() / 50.0, 5f64.sqrt() / 40.0);
    let mut knots = vec![0.0; 4];
    for k in [a, b, c] {
        knots.extend([k; 3]);
    }
    knots.extend([1.0; 4]);
    let pts = [
        (0.0, 0.0),
        (20.0 / 3.0, 0.0),
        (40.0 / 3.0, 0.0),
        (20.0, 0.0),
        (20.0, 4.0),
        (20.0, 8.0),
        (20.0, 12.0),
        (40.0 / 3.0, 12.0),
        (20.0 / 3.0, 12.0),
        (0.0, 12.0),
        (0.0, 8.0),
        (0.0, 4.0),
        (0.0, 0.0),
    ];
    let control = pts.iter().map(|&(x, y)| Vec2::new(x * scale, y * scale)).collect();
    Spline { degree: 3, knots, control, weights: vec![1.0; 13], closed: true, ..Spline::default() }
}

#[test]
fn tessellation_keeps_repeated_knot_corners() {
    for scale in [1.0, 1000.0] {
        let s = rectangle(scale);
        assert!(s.is_valid());
        let corners = [(0.0, 0.0), (20.0, 0.0), (20.0, 12.0), (0.0, 12.0)].map(|(x, y)| Vec2::new(x * scale, y * scale));
        for tol in [0.1, 0.01, 0.001, 1e-6] {
            let pts = s.tessellate(tol * scale);
            assert!(pts.len() <= MAX_SAMPLES + 1, "{} points", pts.len());
            for c in corners {
                let near = pts.iter().map(|p| p.dist(c)).fold(f64::INFINITY, f64::min);
                assert!(near <= 1e-9 * scale, "corner {c:?} missing at tol {tol}, nearest vertex {near}");
            }
            assert!(pts.windows(2).all(|w| w[0] != w[1]), "zero-length join at tol {tol}");
        }
    }
}

#[test]
fn solve_handles_negative_zeros_signed_zero_sums_and_hostile_values() {
    let mut seed = 77_u64;
    for n in [3, 6, 30] {
        let mut a = banded(n, 1, 2, &mut seed);
        // A stored `-0.0` outside the band is still part of the matrix.
        a[0][n - 1] = -0.0;
        a[n - 1][0] = -0.0;
        let b: Vec<f64> = (0..n).map(|i| if i % 2 == 0 { -0.0 } else { 1.0 }).collect();
        assert_same_solution(&a, &b, &format!("negative zeros n={n}"));
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e200, 1e101] {
            let mut ab = a.clone();
            ab[n / 2][n / 2] = bad;
            assert_same_solution(&ab, &b, &format!("{bad:?} in the matrix, n={n}"));
            let mut bb = b.clone();
            bb[n - 1] = bad;
            assert_same_solution(&a, &bb, &format!("{bad:?} in the rhs, n={n}"));
        }
    }
    // Bad values in a narrow band with no corner entry, so the guard (not a full-width matrix) decides.
    for bad in [f64::NAN, f64::INFINITY, 1e200, 1e101] {
        let a = banded(12, 1, 2, &mut seed);
        let mut ab = a.clone();
        ab[5][5] = bad;
        ab[5][6] = 1.0;
        assert_same_solution(&ab, &[1.0; 12], &format!("{bad:?} in a narrow band"));
        let mut b = vec![1.0; 12];
        b[3] = bad;
        assert_same_solution(&a, &b, &format!("{bad:?} in the rhs of a narrow band"));
    }
    // Singular and empty systems.
    assert_same_solution(&[vec![0.0, 0.0], vec![0.0, 1.0]], &[1.0, 1.0], "singular");
    assert_same_solution(&[], &[], "empty");
    assert_eq!(solve(Vec::new(), Vec::new()), Some(Vec::new()));
}

/// Fit points: a wavy line with noise; every `zero_every`-th coordinate is exactly zero.
fn fit_points(n: usize, seed: &mut u64, zero_every: usize) -> Vec<Vec2> {
    (0..n)
        .map(|i| {
            let x = i as f64 * 3.0 + noise(seed);
            let y = (i as f64 * 0.3).sin() * 50.0 + noise(seed) * 5.0;
            if zero_every > 0 && i % zero_every == 0 { Vec2::new(x, 0.0) } else { Vec2::new(x, y) }
        })
        .collect()
}

fn spline_bits(s: &Spline) -> (Vec<u64>, Vec<u64>, Vec<u64>, Vec<u64>, usize) {
    (bits(&s.knots), bits2(&s.control), bits(&s.weights), bits2(&s.fit), s.degree)
}

/// Fit with the banded `solve`, then with the dense reference, and compare every bit.
/// Clears `DENSE_ORACLE` when dropped, so a failing assertion cannot leave it set.
struct OracleOff;
impl Drop for OracleOff {
    fn drop(&mut self) {
        DENSE_ORACLE.set(false);
    }
}

fn assert_fit_unchanged(fit: &[Vec2], closed: bool, opts: FitOptions, what: &str) {
    let _off = OracleOff;
    let new = Spline::fit_with(fit, closed, opts);
    DENSE_ORACLE.set(true);
    let old = Spline::fit_with(fit, closed, opts);
    DENSE_ORACLE.set(false);
    assert_eq!(spline_bits(&old), spline_bits(&new), "{what}");
}

#[test]
fn fits_are_bit_identical_to_the_dense_solver() {
    let mut seed = 2432_u64;
    let tolerant = FitOptions { tolerance: 0.5, ..FitOptions::default() };
    let tangents = FitOptions { start_tangent: Some(Vec2::new(0.0, 1.0)), end_tangent: Some(Vec2::new(1.0, -1.0)), ..FitOptions::default() };
    let chord = FitOptions { knots: crate::KnotParam::Chord, ..FitOptions::default() };
    // Chord-length knots fit open curves with `chord_interpolate` and closed ones with
    // `chord_closed`; the others with `interpolate`, whose end tangents add rows of their own, and
    // with the cyclic matrix.
    let sqrt = FitOptions { knots: crate::KnotParam::SqrtChord, ..FitOptions::default() };
    let uniform = FitOptions { knots: crate::KnotParam::Uniform, ..FitOptions::default() };
    let sqrt_tangents = FitOptions { knots: crate::KnotParam::SqrtChord, ..tangents };
    for n in [3, 4, 5, 7, 12, 30, 100] {
        for round in 0..4 {
            let zero_every = [0, 2, 3, 1][round];
            let pts = fit_points(n, &mut seed, zero_every);
            for closed in [false, true] {
                for (name, opts) in [
                    ("default", FitOptions::default()),
                    ("tolerance", tolerant),
                    ("tangents", tangents),
                    ("chord", chord),
                    ("sqrt", sqrt),
                    ("uniform", uniform),
                    ("sqrt tangents", sqrt_tangents),
                ] {
                    assert_fit_unchanged(&pts, closed, opts, &format!("n={n} closed={closed} {name} zero_every={zero_every}"));
                }
            }
        }
    }
    // Large point sets: open and closed interpolation with chord-length and square-root knots (the
    // closed square-root one is the cyclic matrix, full bandwidth), and a tolerance fit at the size
    // the approximation search still accepts.
    let big = fit_points(1000, &mut seed, 0);
    assert_fit_unchanged(&big, false, FitOptions::default(), "n=1000 open");
    assert_fit_unchanged(&big, false, sqrt, "n=1000 open sqrt");
    assert_fit_unchanged(&big[..150], true, FitOptions::default(), "n=150 closed");
    assert_fit_unchanged(&big[..150], true, sqrt, "n=150 closed sqrt");
    assert_fit_unchanged(&big[..300], false, tolerant, "n=300 tolerance");
    // Repeated points are kinks, which fit each piece on its own.
    let mut kinked = fit_points(40, &mut seed, 0);
    kinked.insert(10, kinked[10]);
    kinked.insert(25, kinked[25]);
    assert_fit_unchanged(&kinked, false, FitOptions::default(), "kinks");
}

#[test]
fn the_cyclic_matrix_of_a_closed_fit_keeps_the_full_sweep() {
    // Corner entries give the closed matrix a full bandwidth; it must still agree with the dense sweep.
    let mut seed = 9_u64;
    for n in [4, 9, 60] {
        let mut a = banded(n, 1, 1, &mut seed);
        a[0][n - 1] = 0.7;
        a[n - 1][0] = -0.3;
        let b: Vec<f64> = (0..n).map(|_| noise(&mut seed)).collect();
        assert_same_solution(&a, &b, &format!("cyclic n={n}"));
    }
}

#[test]
fn tessellation_of_a_smooth_rational_span_stays_within_tolerance() {
    // A quarter circle as a rational quadratic Bezier.
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let s = Spline {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        control: vec![Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)],
        weights: vec![1.0, h, 1.0],
        ..Spline::default()
    };
    for tol in [0.1, 0.01, 0.001] {
        let pts = s.tessellate(tol);
        for w in pts.windows(2) {
            let mid = (w[0] + w[1]) * 0.5;
            assert!(10.0 - mid.dist(Vec2::ZERO) <= tol, "chord sag over {tol}");
        }
    }
}

/// Control points count as copies only where they repeat: a closed spline whose knots wrap but
/// whose last control points don't repeat the first ones keeps every control point its own.
#[test]
fn only_repeated_control_points_are_copies() {
    let v = Vec2::new;
    let square = [v(0.0, 0.0), v(4.0, 0.0), v(4.0, 4.0), v(0.0, 4.0)];
    let wraps = Spline {
        degree: 2,
        knots: (0..9).map(f64::from).collect(),
        control: square.iter().chain(&square[..2]).copied().collect(),
        closed: true,
        ..Spline::default()
    };
    assert!(wraps.wraps() && wraps.distinct_controls() < wraps.control.len());
    assert_eq!(wraps.control_copies(0), [0, 4]);

    let tail = Spline {
        degree: 2,
        knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0, 4.0],
        control: square.iter().copied().chain([v(2.0, 0.0)]).collect(),
        closed: true,
        ..Spline::default()
    };
    assert!(tail.is_valid() && tail.wraps());
    assert_eq!(tail.distinct_controls(), tail.control.len());
    assert_eq!(tail.control_copies(0), [0]);

    let first_again = Spline { control: square.iter().copied().chain([v(0.0, 0.0)]).collect(), ..tail };
    assert!(first_again.is_valid() && first_again.wraps());
    assert_eq!(first_again.distinct_controls(), first_again.control.len());
    assert_eq!(first_again.control_copies(0), [0]);
}

#[test]
fn a_short_parameter_span_keeps_its_curved_peak() {
    let s = Spline {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 0.05, 0.05, 0.08, 0.08, 1.0, 1.0, 1.0],
        control: vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(3.0, 10.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(5.0, 0.0),
            Vec2::new(6.0, 0.0),
        ],
        ..Spline::default()
    };
    // At this tolerance the old parameter-length allocation gives the middle span one segment.
    let points = s.tessellate(0.2);
    let peak = s.eval(0.065);
    assert!(points.iter().any(|p| p.y > 0.95 * peak.y), "short curved span lost its peak: {points:?}");
    for knot in [0.05, 0.08] {
        assert!(points.iter().any(|p| p.near(s.eval(knot), 1e-9)), "missing repeated knot {knot}");
    }
    assert!(points.len() <= MAX_SAMPLES + 1);
}

#[test]
fn a_collinear_span_that_doubles_back_is_not_flattened_to_its_endpoints() {
    let s = Spline {
        degree: 3,
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        control: vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(-10.0, 0.0), Vec2::new(0.0, 0.0)],
        ..Spline::default()
    };
    let points = s.tessellate(0.1);
    assert!(points.iter().any(|p| p.x > 2.0));
    assert!(points.iter().any(|p| p.x < -2.0));
    assert!(points.len() <= MAX_SAMPLES + 1);
}

#[test]
fn tessellation_with_nonfinite_control_coordinates_does_not_underflow_the_span_budget() {
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let s = Spline {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 0.05, 0.05, 1.0, 1.0, 1.0],
            control: vec![Vec2::new(0.0, 0.0), Vec2::new(value, 1.0), Vec2::new(2.0, 0.0), Vec2::new(3.0, 1.0), Vec2::new(4.0, 0.0)],
            ..Spline::default()
        };
        assert!(s.is_valid());
        let points = s.tessellate(0.1);
        assert!(!points.is_empty() && points.len() <= MAX_SAMPLES + 1);
    }
}

/// The knot spans of [`wavy_ring`].
const RING_SPANS: usize = 120;

/// A cubic of `RING_SPANS` uniform knot spans that closes on itself: a ring of `radius` with
/// seventeen small waves (#3920's synthetic block).
#[expect(clippy::cast_precision_loss, reason = "A few hundred control points, exact as f64.")]
fn wavy_ring(radius: f64) -> Spline {
    let n = RING_SPANS + 3;
    let control = (0..n)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / (n - 1) as f64;
            let r = radius * (1.0 + 0.03 * (17.0 * a).sin());
            Vec2::new(r * a.cos(), r * a.sin())
        })
        .collect();
    let s = Spline::from_control(control, 3);
    assert_eq!(s.knot_spans().count(), RING_SPANS);
    s
}

/// How far the curve `s`, probed twenty times in each knot span (a narrow one as well), lies
/// from the polyline `pts`.
fn deviation(s: &Spline, pts: &[Vec2]) -> f64 {
    let to_segment = |p: Vec2, a: Vec2, b: Vec2| {
        let d = b - a;
        let t = if d.dot(d) > 0.0 { ((p - a).dot(d) / d.dot(d)).clamp(0.0, 1.0) } else { 0.0 };
        p.dist(a + d * t)
    };
    s.knot_spans()
        .flat_map(|(a, b)| (0..=20_u32).map(move |i| s.eval(a + (b - a) * f64::from(i) / 20.0)))
        .map(|p| pts.windows(2).map(|w| to_segment(p, w[0], w[1])).fold(f64::INFINITY, f64::min))
        .fold(0.0, f64::max)
}

/// A spline with many knot spans samples by its tolerance (#3920, #3872): coarse enough, each
/// span is one segment, rational or not, and a small copy takes fewer points than a large one.
#[test]
fn many_span_tessellation_follows_the_tolerance() {
    let ring = wavy_ring(10.0);
    let rational = Spline { weights: (0..ring.control.len()).map(|i| if i % 2 == 0 { 1.0 } else { 0.8 }).collect(), ..ring.clone() };
    for s in [ring, rational] {
        let coarse = s.tessellate(10.0).len();
        assert!(coarse <= 2 * RING_SPANS + 1, "{coarse} points at a tolerance the size of the ring");
        assert!(coarse < s.tessellate(0.01).len());
    }
    let (small, large) = (wavy_ring(0.1).tessellate(0.01).len(), wavy_ring(1.0).tessellate(0.01).len());
    assert!(small < large, "radius 0.1: {small} points, radius 1: {large}");
}

/// The knots of `spans` quadratic spans that meet with a double knot, each `width` wide.
fn bezier_knots(spans: u32, width: f64) -> Vec<f64> {
    let mut knots = vec![0.0; 3];
    knots.extend((1..spans).flat_map(|i| [f64::from(i) * width; 2]));
    knots.extend([f64::from(spans) * width; 3]);
    knots
}

/// `n` control points at the origin, the second one raised to `height`.
fn one_raised(n: usize, height: f64) -> Vec<Vec2> {
    (0..n).map(|i| Vec2::new(0.0, if i == 1 { height } else { 0.0 })).collect()
}

/// A rational spline whose spans are longer than the tolerance takes the segments its bend
/// needs, not 8 x degree for every span (#3872): with mild weights the 120-span ring samples
/// about as the plain ring does, and the curve stays within the tolerance; so does a span with
/// a heavy weight.
#[test]
fn rational_spans_longer_than_the_tolerance_sample_by_their_bend() {
    let ring = wavy_ring(10.0);
    let rational = Spline { weights: (0..ring.control.len()).map(|i| if i % 2 == 0 { 1.0 } else { 0.8 }).collect(), ..ring.clone() };
    let mut seed = 11_u64;
    let control: Vec<Vec2> = (0..12).map(|_| Vec2::new(10.0 * noise(&mut seed), 10.0 * noise(&mut seed))).collect();
    let heavy = Spline { weights: (0..control.len()).map(|i| if i == 5 { 20.0 } else { 1.0 }).collect(), ..Spline::from_control(control, 3) };
    for tol in [0.1, 0.01] {
        let plain = ring.tessellate(tol).len();
        let pts = rational.tessellate(tol);
        assert!(pts.len() < 8 * rational.degree * RING_SPANS, "{} points at tolerance {tol}", pts.len());
        assert!(pts.len() <= 3 * plain, "{} points at tolerance {tol}, the plain ring {plain}", pts.len());
        for s in [&rational, &heavy] {
            let pts = s.tessellate(tol);
            let off = deviation(s, &pts);
            assert!(off <= tol, "{off} off at tolerance {tol}");
        }
    }
}

/// A row of five quadratic arches whose middle control points weigh 1000 times (or a
/// thousandth of) their ends stays within the tolerance without running to the cap, where
/// each span would lose the segments it needs: a weight that only speeds the curve along
/// does not bend it.
#[test]
fn very_unequal_weights_stay_within_the_tolerance_below_the_cap() {
    let control: Vec<Vec2> = (0..11_u32).map(|i| Vec2::new(f64::from(i), f64::from(i % 2))).collect();
    let arches = Spline { degree: 2, knots: bezier_knots(5, 1.0), control, ..Spline::default() };
    for middle in [1000.0, 0.001] {
        let s = Spline { weights: (0..arches.control.len()).map(|i| if i % 2 == 1 { middle } else { 1.0 }).collect(), ..arches.clone() };
        for tol in [0.1, 0.01] {
            let pts = s.tessellate(tol);
            assert!(pts.len() < MAX_SAMPLES, "middle weight {middle}: {} points at tolerance {tol}", pts.len());
            let off = deviation(&s, &pts);
            assert!(off <= tol, "middle weight {middle}: {off} off at tolerance {tol}");
        }
    }
}

/// Heavy-weight arches whose bound is loose do not take the cap's segments from the other
/// spans of the same spline: forty tall arches of weight 1 after them stay within the
/// tolerance, as they did before rational spans were bounded (#3872).
#[test]
fn heavy_weight_spans_do_not_starve_the_others_at_the_cap() {
    for (heavy, arches) in [(1000.0, 5_u32), (100.0, 10)] {
        let (mut control, mut weights, mut x) = (vec![Vec2::ZERO], vec![1.0], 0.0);
        for _ in 0..arches {
            control.extend([Vec2::new(x + 1.0, 1.0), Vec2::new(x + 2.0, 0.0)]);
            weights.extend([heavy, 1.0]);
            x += 2.0;
        }
        for _ in 0..40 {
            control.extend([Vec2::new(x + 0.5, 10.0), Vec2::new(x + 1.0, 0.0)]);
            weights.extend([1.0, 1.0]);
            x += 1.0;
        }
        let s = Spline { degree: 2, knots: bezier_knots(arches + 40, 1.0), control, weights, ..Spline::default() };
        let tol = 1e-3;
        let off = deviation(&s, &s.tessellate(tol));
        assert!(off <= tol, "{arches} arches of weight {heavy}: {off} off at tolerance {tol}");
    }
}

/// A rational degree-1 span lies on its chord whatever its weights, so each takes one segment
/// (at a tolerance where the whole spline's count is below its number of spans).
#[test]
fn a_rational_degree_one_span_takes_one_segment() {
    let control: Vec<Vec2> = (0..51_u32).map(|i| Vec2::new(f64::from(i), f64::from(i % 2))).collect();
    let s = Spline { weights: (0..control.len()).map(|i| if i % 2 == 1 { 1000.0 } else { 1.0 }).collect(), ..Spline::from_control(control, 1) };
    let spans = s.knot_spans().count();
    let pts = s.tessellate(0.25);
    assert_eq!(pts.len(), spans + 1, "{spans} straight spans");
    assert!(deviation(&s, &pts) <= 1e-9);
}

/// A rational spline that jumps at an interior knot repeated `degree + 1` times is drawn
/// exactly as before #3872: a span's bound stops at its end knot, but its last step is drawn
/// across the jump. Before, every span longer than the tolerance (as both are here) took its
/// count from its control polygon; the same curve with every weight negated (each point is
/// unchanged but for the sign of a zero, and no weight is positive) still does.
#[test]
fn a_rational_spline_that_jumps_at_a_knot_is_sampled_as_before() {
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0];
    let control = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 2.0), Vec2::new(2.0, 0.0), Vec2::new(3.0, 5.0), Vec2::new(4.0, 7.0), Vec2::new(5.0, 5.0)];
    let weights = vec![1.0, 3.0, 1.0, 1.0, 0.5, 1.0];
    let s = Spline { degree: 2, knots, control, weights: weights.clone(), ..Spline::default() };
    let negated = Spline { weights: weights.iter().map(|w| -w).collect(), ..s.clone() };
    for tol in [0.1, 0.01, 0.001] {
        assert_eq!(s.tessellate(tol), negated.tessellate(tol), "tolerance {tol}");
    }
}

/// A rational spline with more spans than the cap has segments, each with positive weights and
/// a bound, is drawn on the one even grid over its domain, as before #3872 (its spans' bounds
/// could not be used; they are not computed there).
#[test]
fn a_rational_spline_with_more_spans_than_the_cap_takes_one_grid() {
    let control: Vec<Vec2> = (0..MAX_SAMPLES + 3).map(|i| Vec2::new(i as f64, (i % 2) as f64)).collect();
    let s = Spline { weights: (0..control.len()).map(|i| if i % 2 == 1 { 2.0 } else { 1.0 }).collect(), ..Spline::from_control(control, 2) };
    assert_eq!(s.knot_spans().count(), MAX_SAMPLES + 1);
    for tol in [1.0, 0.01] {
        assert_eq!(s.tessellate(tol), s.samples(s.sample_count(tol)).collect::<Vec<_>>(), "tolerance {tol}");
    }
}

/// A span is taken as flat only when each weight it uses is positive: with fewer weights than
/// control points the rest are 1, and one that is not positive lets the span leave its hull.
#[test]
fn a_span_with_a_weight_that_is_not_positive_is_not_taken_as_flat() {
    let s = Spline { degree: 2, knots: bezier_knots(17, 1.0), control: one_raised(35, 0.5), weights: vec![1.0, -0.9], ..Spline::default() };
    let pts = s.tessellate(1.0);
    let off = deviation(&s, &pts);
    assert!(off <= 1.0, "{off} off at tolerance 1");
}

/// With fewer samples per span the curve still stays within the tolerance asked for.
#[test]
fn span_sampling_stays_within_the_tolerance() {
    let peak = Spline {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 0.05, 0.05, 0.08, 0.08, 1.0, 1.0, 1.0],
        control: [(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (3.0, 10.0), (4.0, 0.0), (5.0, 0.0), (6.0, 0.0)].map(|(x, y)| Vec2::new(x, y)).to_vec(),
        ..Spline::default()
    };
    let loop_ = Spline::from_control([(0.0, 0.0), (4.0, 3.0), (-1.0, 3.0), (3.0, 0.0)].map(|(x, y)| Vec2::new(x, y)).to_vec(), 3);
    let mut seed = 5_u64;
    let quintic = Spline::from_control((0..12).map(|_| Vec2::new(noise(&mut seed), noise(&mut seed))).collect(), 5);
    // More spans than the whole spline's count at a coarse tolerance, all straight but the first,
    // which rises to half the height of its middle control point.
    let mut knots = vec![0.0; 3];
    knots.extend((1..120).flat_map(|i| [f64::from(i); 2]));
    knots.extend([120.0; 3]);
    let control = (0..=240).map(|i| Vec2::new(f64::from(i), if i == 1 { 10.0 } else { 0.0 })).collect();
    let arch = Spline { degree: 2, knots, control, ..Spline::default() };
    // The same kind of arch over knots so large that their bare differences take a second
    // derivative to zero.
    let huge = Spline { degree: 2, knots: bezier_knots(17, 1e200), control: one_raised(35, 10.0), ..Spline::default() };
    let mut all = vec![peak, loop_, quintic, arch, huge, wiggly(false), wavy_ring(1.0), wavy_ring(10.0), rectangle(1.0)];
    all.extend(samples());
    for s in all {
        let size = Bounds2::from_points(s.control.iter().copied());
        let size = size.min.dist(size.max);
        for rel in [1.0, 0.1, 1e-2, 1e-3] {
            let tol = rel * size;
            let pts = s.tessellate(tol);
            let off = deviation(&s, &pts);
            assert!(off <= tol, "degree {} with {} control points at tolerance {tol}: {off} off", s.degree, s.control.len());
        }
    }
}

/// Callers pass absolute tolerances (1e-3 in snaps, offsets, hatch boundaries), so a spline far
/// smaller than the tolerance keeps the scale-free floor of eight segments per degree that
/// `sample_count` gives a whole spline, rather than one segment per span.
#[test]
fn a_tiny_spline_keeps_the_whole_spline_floor() {
    let fit = Spline::from_fit_points(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 2.0), Vec2::new(3.0, 1.0), Vec2::new(4.0, 4.0), Vec2::new(6.0, 0.0)]);
    let tiny = scaled(&fit, 1e-3);
    assert!(tiny.knot_spans().count() < 8 * tiny.degree);
    let pts = tiny.tessellate(1.0);
    assert!(pts.len() > 8 * tiny.degree, "{} points", pts.len());
}

/// How far the exact curve `d` to the left of `s` strays from `copy`.
fn offset_error(s: &Spline, d: f64, copy: &Spline) -> f64 {
    let (lo, hi) = s.domain();
    let drawn = copy.tessellate(1e-6);
    let far = |t: f64| {
        let p = s.eval(t) + s.derivative(t).normalized().perp() * d;
        drawn.windows(2).map(|w| crate::Line::new(w[0], w[1]).dist(p)).fold(f64::INFINITY, f64::min)
    };
    (0..=500).map(|i| far(lo + (hi - lo) * f64::from(i) / 500.0)).fold(0.0, f64::max)
}

/// The offset takes the points the shape needs for the tolerance, whatever the size of the drawing.
#[test]
fn an_offset_spline_keeps_the_tolerance_with_few_points() {
    let v = Vec2::new;
    let arch = [v(0.0, 0.0), v(20.0, 30.0), v(50.0, 40.0), v(80.0, 30.0), v(100.0, 0.0)];
    let ends = FitOptions { start_tangent: Some(v(0.0, 1.0)), ..FitOptions::default() };
    for s in [
        Spline::from_fit_points(&arch),
        Spline::fit_with(&arch, false, ends),
        Spline::from_fit_points_closed(&[v(0.0, 0.0), v(100.0, 0.0), v(100.0, 60.0), v(0.0, 60.0)]),
        Spline::from_control(arch.to_vec(), 3),
        Spline::from_control(arch.to_vec(), 4),
        Spline { weights: vec![1.0, 2.0, 1.0, 3.0, 1.0], ..Spline::from_control(arch.to_vec(), 3) },
    ] {
        for d in [5.0, -5.0] {
            let [coarse, fine] = [1e-1, 1e-3].map(|tol| {
                let copy = s.offset(d, tol).unwrap_or_else(|| panic!("no offset by {d} within {tol} of {s:?}"));
                assert_eq!((copy.closed, copy.is_periodic()), (s.closed, s.is_periodic()));
                let error = offset_error(&s, d, &copy);
                assert!(error < 1.5 * tol, "{error} for {tol}, {d} from {s:?}");
                copy.fit.len()
            });
            assert!(coarse < fine && fine < 60, "{coarse} and {fine} points, {d} from {s:?}");
            let mut large = s.clone();
            large.transform(&crate::Mat3::scale(1e4, 1e4));
            assert_eq!(large.offset(d * 1e4, 1e3).unwrap().fit.len(), coarse);
        }
    }
    // A long wavy one takes more points than a short one, not a looser fit.
    let wave: Vec<Vec2> = (0..=200_u32).map(|i| v(f64::from(i) * 50.0, if i % 2 == 0 { 0.0 } else { 30.0 })).collect();
    let wave = Spline::from_fit_points(&wave);
    let error = offset_error(&wave, 0.5, &wave.offset(0.5, 0.01).unwrap());
    assert!(error < 0.05, "{error}");
}

/// A chain of cubics whose joins turn a little (a Bézier chain's triple knots) is cut at the
/// joins, each piece offset and the copies joined: the copy follows the exact parallel curve,
/// while a join that turns by a corner still has none.
#[test]
fn a_chain_with_slightly_turning_joins_has_an_offset() {
    let v = Vec2::new;
    let chain = |turn: f64| {
        let mut control = vec![v(0.0, 0.0)];
        for j in 0..20_u32 {
            let (a, b) = (f64::from(j) * 30.0, f64::from(j + 1) * 30.0);
            let (up, down) = (if j.is_multiple_of(2) { 0.4 } else { -0.4 }, if j.is_multiple_of(2) { -0.4 } else { 0.4 });
            control.push(v(a, 0.0) + Vec2::from_angle(up + turn / 2.0) * 6.0);
            control.push(v(b, 0.0) - Vec2::from_angle(down - turn / 2.0) * 6.0);
            control.push(v(b, 0.0));
        }
        let mut s = Spline::from_control(control, 3);
        s.knots = std::iter::once(0).chain((0..=20).flat_map(|k| [k; 3])).chain(std::iter::once(20)).map(f64::from).collect();
        s
    };
    let s = chain(0.002);
    assert!(s.is_valid());
    for d in [1.0, -1.0] {
        let copy = s.offset(d, 1e-2).unwrap_or_else(|| panic!("no offset by {d}"));
        assert!(!copy.closed && copy.is_valid());
        // Not at a join, where the exact parallel curve is two points a little apart.
        let (lo, hi) = s.domain();
        let drawn = copy.tessellate(1e-6);
        let worst = (0..400)
            .map(|i| {
                let t = lo + (hi - lo) * (f64::from(i) + 0.5) / 400.0;
                let p = s.eval(t) + s.derivative(t).normalized().perp() * d;
                drawn.windows(2).map(|w| crate::Line::new(w[0], w[1]).dist(p)).fold(f64::INFINITY, f64::min)
            })
            .fold(0.0, f64::max);
        assert!(worst < 2e-2, "{worst} off, {d} from the chain");
    }
    // A join that turns by 0.3 leaves a gap of 0.3 at distance 1: a corner.
    assert!(chain(0.3).offset(1.0, 1e-2).is_none());
}

/// A closed chain of four cubics round a circle of radius 10, a chain's triple knots at the joins
/// (and where it starts), the curves at each join differing in direction by `turn`.
fn closed_chain(turn: f64) -> Spline {
    let kappa = 0.552_284_749_8 * 10.0;
    let quarter = std::f64::consts::FRAC_PI_2;
    let at = |j: u32| Vec2::from_angle(f64::from(j) * quarter) * 10.0;
    // The direction of travel at join `j`, turned by `by`.
    let turned = |j: u32, by: f64| Vec2::from_angle(f64::from(j) * quarter + quarter + by);
    let mut control = vec![at(0)];
    for j in 0..4 {
        control.push(at(j) + turned(j, turn / 2.0) * kappa);
        control.push(at(j + 1) - turned(j + 1, -turn / 2.0) * kappa);
        control.push(at(j + 1));
    }
    let mut s = Spline::from_control(control, 3);
    s.knots = std::iter::once(0).chain((0..=4).flat_map(|k| [k; 3])).chain(std::iter::once(4)).map(f64::from).collect();
    s.closed = true;
    s
}

/// A closed chain whose joins, and start, turn a little has a closed offset that follows the
/// exact parallel curve, while one with a corner has none.
#[test]
fn a_closed_chain_with_slightly_turning_joins_has_a_closed_offset() {
    let s = closed_chain(0.002);
    assert!(s.is_valid());
    for (d, r) in [(1.0, 9.0), (-1.0, 11.0)] {
        let copy = s.offset(d, 1e-2).unwrap_or_else(|| panic!("no offset by {d}"));
        assert!(copy.closed && copy.is_valid());
        let (lo, hi) = copy.domain();
        assert!(copy.eval(lo).near(copy.eval(hi), 1e-9));
        let drawn = copy.tessellate(1e-6);
        let worst = (0..400)
            .map(|i| {
                let p = Vec2::from_angle((f64::from(i) + 0.5) * crate::TAU / 400.0) * r;
                drawn.windows(2).map(|w| crate::Line::new(w[0], w[1]).dist(p)).fold(f64::INFINITY, f64::min)
            })
            .fold(0.0, f64::max);
        assert!(worst < 3e-2, "{worst} off, {d} from the chain");
    }
    assert!(closed_chain(0.3).offset(1.0, 1e-2).is_none());
}

#[test]
fn an_offset_with_a_turn_only_at_the_seam_keeps_editable_closed_fit_data() {
    let mut source = closed_chain(0.0);
    // Change the outgoing tangent at the seam without changing the other joins.
    source.control[1].x += 0.02;
    let (lo, hi) = source.domain();
    let parallel = |t| source.eval(t) + source.derivative(t).normalized().perp();
    let (first, last) = (parallel(lo), parallel(hi));
    let gap = first.dist(last);
    assert!(source.offset(1.0, gap / 2.0).is_none());
    let copy = source.offset(1.0, gap).unwrap();
    assert!(copy.closed && copy.is_valid());
    let (lo, hi) = copy.domain();
    assert!(copy.eval(lo).near(copy.eval(hi), 1e-9));
    assert!(copy.fit.first().is_some_and(|p| p.near(first.mid(last), 1e-9)));
    assert!(copy.fit.last().is_some_and(|p| !p.near(first.mid(last), 1e-9)));
    let refit = copy.refit(&copy.fit, copy.closed);
    assert_eq!(copy, refit, "refitting with the stored tolerance changed the copy");
    let error = offset_error(&source, 1.0, &copy);
    assert!(error < 1.5 * gap, "{error} off the exact parallel curve with tolerance {gap}");
}

#[test]
fn a_spline_with_no_smooth_offset_has_none() {
    let v = Vec2::new;
    // The bend at the top is sharper than the distance on its inside.
    let bend = Spline::from_fit_points(&[v(0.0, 0.0), v(9.0, 30.0), v(10.0, 31.0), v(11.0, 30.0), v(20.0, 0.0)]);
    assert!(bend.offset(-6.0, 1e-2).is_none() && bend.offset(6.0, 1e-2).is_some());
    let corner = Spline::from_control(vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0)], 1);
    let line = Spline::from_control(vec![v(0.0, 0.0), v(10.0, 0.0)], 1);
    assert!(line.offset(1.0, 1e-3).is_some());
    // A corner, whether or not a loose tolerance or a short piece would hide it, and one where a
    // closed curve starts.
    let drop = Spline { closed: true, ..Spline::from_control(vec![v(0.0, 0.0), v(10.0, 20.0), v(-10.0, 20.0), v(0.0, 0.0)], 3) };
    for (s, tol) in [(&corner, 1e-3), (&corner, 0.5), (&drop, 1e-3)] {
        assert!(s.offset(1.0, tol).is_none() && s.offset(-1.0, tol).is_none(), "{s:?}");
    }
    // Nothing to offset, or nothing to measure with.
    let still = Spline::from_control(vec![v(1.0, 1.0); 4], 3);
    let flat = Spline { knots: vec![0.0; 8], ..cubic() };
    let huge = Spline { knots: vec![-1e308, -1e308, -1e308, -1e308, 1e308, 1e308, 1e308, 1e308], ..cubic() };
    // More points than a spline is fitted through, which would not follow them.
    let circle = (0..5000).map(|i| Vec2::from_angle(f64::from(i) * crate::TAU / 5000.0) * 100.0).collect::<Vec<_>>();
    for s in [still, flat, huge, Spline::default(), Spline::from_fit_points_closed(&circle)] {
        assert!(s.offset(1.0, 1e-3).is_none(), "{} points", s.control.len());
    }
    for (d, tol) in [(f64::NAN, 1e-3), (f64::INFINITY, 1e-3), (1.0, 0.0), (1.0, f64::NAN), (1.0, f64::INFINITY)] {
        assert!(line.offset(d, tol).is_none(), "{d} {tol}");
    }
}

fn cubic() -> Spline {
    Spline::from_control(vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 2.0), Vec2::new(3.0, 2.0), Vec2::new(4.0, 0.0)], 3)
}

/// Three cubics in a row as the SVG importer builds them, knots `0 0 0 0 1 1 1 2 2 2 3 3 3 3`.
fn svg_chain() -> Spline {
    let v = Vec2::new;
    let control =
        vec![v(0.0, 0.0), v(1.0, 2.0), v(3.0, 2.0), v(4.0, 0.0), v(5.0, -2.0), v(7.0, -2.0), v(8.0, 0.0), v(9.0, 3.0), v(11.0, 1.0), v(12.0, 0.0)];
    let mut s = Spline::from_control(control, 3);
    s.knots = std::iter::once(0).chain((0..=3).flat_map(|k| [k; 3])).chain(std::iter::once(3)).map(f64::from).collect();
    s
}

#[test]
fn a_bezier_chain_is_only_cubic_pieces_with_triple_joins() {
    let v = Vec2::new;
    let chain = svg_chain();
    let rescaled = Spline { knots: chain.knots.iter().map(|k| k / 3.0).collect(), ..chain.clone() };
    let closed = chain.joined(&Spline::from_line(v(12.0, 0.0), v(0.0, 0.0), 3)).unwrap();
    for s in [&chain, &rescaled, &closed] {
        assert!(s.is_valid() && s.is_bezier_chain(), "{s:?}");
    }
    let single = cubic();
    let uniform = Spline::from_control(chain.control[..7].to_vec(), 3);
    let quadratic = Spline {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        control: vec![v(0.0, 0.0), v(1.0, 2.0), v(2.0, 0.0), v(3.0, -2.0), v(4.0, 0.0)],
        ..Spline::default()
    };
    let double = Spline { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0], control: chain.control[..6].to_vec(), ..chain.clone() };
    let mut weighted = chain.clone();
    weighted.weights = vec![1.0; chain.control.len()];
    weighted.weights[2] = 2.0;
    let mut unclamped = chain.clone();
    unclamped.knots[0] = -1.0;
    for s in [&single, &uniform, &quadratic, &double, &weighted, &unclamped] {
        assert!(s.is_valid() && !s.is_bezier_chain(), "{s:?}");
    }
}

/// Only a chain of Béziers is cut where it turns at a join: a quadratic chain, whose joins turn
/// as little, has a corner at each of them, as any spline that turns at a knot does.
#[test]
fn a_spline_that_is_not_a_bezier_chain_is_not_cut_at_its_knots() {
    let v = Vec2::new;
    let turn = 0.002;
    let mut control = vec![v(0.0, 0.0)];
    for j in 0..20_u32 {
        let (a, b) = (f64::from(j) * 30.0, f64::from(j + 1) * 30.0);
        let up = if j.is_multiple_of(2) { 0.4 } else { -0.4 };
        // The one inner point of a quadratic leaves the start at `up` and reaches the end at -`up`.
        let mid = v(a, 0.0) + Vec2::from_angle(up + turn / 2.0) * (15.0 / (up + turn / 2.0).cos());
        control.push(mid);
        control.push(v(b, 0.0));
    }
    let mut s = Spline::from_control(control, 2);
    s.knots = std::iter::once(0).chain((0..=20).flat_map(|k| [k; 2])).chain(std::iter::once(20)).map(f64::from).collect();
    assert!(s.is_valid() && !s.is_bezier_chain());
    // The joins do turn, by a little.
    let turns = (1..20)
        .map(f64::from)
        .map(|t| s.derivative(t - 1e-9).normalized().cross(s.derivative(t + 1e-9).normalized()).abs())
        .filter(|sin| *sin > 1e-3 && *sin < 1e-2)
        .count();
    assert_eq!(turns, 19);
    assert!(s.offset(1.0, 1e-2).is_none());
}
