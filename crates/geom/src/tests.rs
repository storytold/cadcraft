use crate::*;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn angles_normalize() {
    assert!(close(norm_angle(-PI / 2.0), 3.0 * PI / 2.0));
    assert!(close(ccw_sweep(0.0, 0.0), TAU));
    assert!(angle_in_sweep(0.1, 6.0, 0.5));
    assert!(!angle_in_sweep(3.0, 6.0, 0.5));
}

#[test]
fn mat_inverse_roundtrip() {
    let m = Mat3::rotate_about(Vec2::new(3.0, 4.0), 0.7).then(Mat3::scale(2.0, 2.0));
    let inv = m.inverse().unwrap();
    let p = Vec2::new(10.0, -2.0);
    let q = inv.apply(m.apply(p));
    assert!(q.near(p, 1e-9));
}

#[test]
fn mirror_matrix() {
    let m = Mat3::mirror(Vec2::ZERO, Vec2::new(1.0, 1.0));
    assert!(m.apply(Vec2::new(1.0, 0.0)).near(Vec2::new(0.0, 1.0), 1e-12));
    assert!(m.is_mirroring());
}

#[test]
fn circle_through_three_points() {
    let c = Circle::from_3_points(Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(-1.0, 0.0)).unwrap();
    assert!(c.center.near(Vec2::ZERO, 1e-9));
    assert!(close(c.radius, 1.0));
    assert!(Circle::from_3_points(Vec2::ZERO, Vec2::X, Vec2::X * 2.0).is_none());
}

#[test]
fn arc_three_points_direction() {
    let a = Arc::from_3_points(Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(-1.0, 0.0)).unwrap();
    assert!(close(a.sweep(), PI));
    assert!(a.mid_point().near(Vec2::new(0.0, 1.0), 1e-9));
    let b = Arc::from_3_points(Vec2::new(1.0, 0.0), Vec2::new(0.0, -1.0), Vec2::new(-1.0, 0.0)).unwrap();
    assert!(b.mid_point().near(Vec2::new(0.0, -1.0), 1e-9));
}

#[test]
fn arc_bounds_include_quadrants() {
    let a = Arc::new(Vec2::ZERO, 2.0, 0.0, PI);
    let b = a.bounds();
    assert!(close(b.max.y, 2.0));
    assert!(close(b.min.y, 0.0));
}

#[test]
fn bulge_semicircle() {
    let (arc, ccw) = bulge_to_arc(Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), 1.0).unwrap();
    assert!(ccw);
    assert!(arc.center.near(Vec2::new(1.0, 0.0), 1e-9));
    assert!(close(arc.radius, 1.0));
    // CCW from (0,0) to (2,0) around (1,0) passes below.
    assert!(arc.mid_point().near(Vec2::new(1.0, -1.0), 1e-9));
    let (arc2, ccw2) = bulge_to_arc(Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), -1.0).unwrap();
    assert!(!ccw2);
    assert!(arc2.mid_point().near(Vec2::new(1.0, 1.0), 1e-9));
}

#[test]
fn bulge_quarter_arc() {
    let b = arc_to_bulge(PI / 2.0);
    let (arc, _) = bulge_to_arc(Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), b).unwrap();
    assert!(arc.center.near(Vec2::ZERO, 1e-9));
    assert!(close(arc.sweep(), PI / 2.0));
}

#[test]
fn tiny_bulge_is_not_a_full_circle() {
    let a = Vec2::new(0.0, 0.0);
    let b = Vec2::new(10.0, 0.0);
    let p = Polyline { vertices: vec![PolyVertex::with_bulge(a, 1e-10), PolyVertex::new(b)], closed: false };
    assert!((p.len() - 10.0).abs() < 1e-6, "len={}", p.len());
    let bb = p.bounds();
    assert!(bb.max.x < 10.001 && bb.max.y < 0.001 && bb.min.y > -0.001, "bounds={bb:?}");
}

#[test]
fn polyline_area_and_length() {
    let p = Polyline::from_points(&[Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(4.0, 3.0), Vec2::new(0.0, 3.0)], true);
    assert!(close(p.area(), 12.0));
    assert!(close(p.len(), 14.0));
    assert!(p.contains(Vec2::new(1.0, 1.0)));
    assert!(!p.contains(Vec2::new(5.0, 1.0)));
}

#[test]
fn line_intersections() {
    let a = Line::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
    let b = Line::new(Vec2::new(0.0, 10.0), Vec2::new(10.0, 0.0));
    assert!(line_line(&a, &b).unwrap().near(Vec2::new(5.0, 5.0), 1e-9));
    let c = Line::new(Vec2::new(20.0, 0.0), Vec2::new(30.0, -10.0));
    assert!(line_line(&a, &c).is_none());
}

#[test]
fn line_circle_hits() {
    let l = Line::new(Vec2::new(-5.0, 0.0), Vec2::new(5.0, 0.0));
    let hits = line_circle(&l, &Circle::new(Vec2::ZERO, 2.0));
    assert_eq!(hits.len(), 2);
    let segs = intersect_segments(&Segment::Line(l), &Segment::Arc { arc: Arc::new(Vec2::ZERO, 2.0, 0.0, PI / 2.0), ccw: true });
    assert_eq!(segs.len(), 1);
    assert!(segs[0].near(Vec2::new(2.0, 0.0), 1e-9));
}

#[test]
fn circle_circle_hits() {
    let h = circle_circle(&Circle::new(Vec2::ZERO, 5.0), &Circle::new(Vec2::new(8.0, 0.0), 5.0));
    assert_eq!(h.len(), 2);
    assert!(h.iter().all(|p| close(p.x, 4.0) && close(p.y.abs(), 3.0)));
}

#[test]
fn tangent_circles_far_from_the_origin_touch_once() {
    // Far from the origin at non-binary centres, drawn the way a user would (centre + dir * d):
    // the centre distance carries one ulp of the coordinates, far more than an ulp of the radii.
    for (base, r1, r2) in [
        (Vec2::new(5000.1, 3000.3), 13.75, 6.25),
        (Vec2::new(350_000.123, 4_500_000.456), 25.0, 10.0),
        (Vec2::new(10_000_000.37, -29_999_999.89), 0.5, 0.125),
    ] {
        let first = Circle::new(base, r1);
        for k in 0..360 {
            let a = (k as f64).to_radians();
            let dir = Vec2::new(a.cos(), a.sin());
            for d in [r1 + r2, r1 - r2] {
                let second = Circle::new(base + dir * d, r2);
                for hits in [circle_circle(&first, &second), circle_circle(&second, &first)] {
                    assert_eq!(hits.len(), 1, "{base:?} angle {k}°, d {d}: {hits:?}");
                    assert!(hits[0].dist(base + dir * r1) < 1e-6, "{base:?} angle {k}°, d {d}: {hits:?}");
                }
            }
            // A real gap of a micron is still a miss there.
            let apart = Circle::new(base + dir * (r1 + r2 + 1e-6), r2);
            assert!(circle_circle(&first, &apart).is_empty(), "{base:?} angle {k}°: gap");
            assert!(circle_circle(&apart, &first).is_empty(), "{base:?} angle {k}°: gap");
        }
    }
}

#[test]
fn tangent_circles_off_the_axes_touch_once() {
    // A fillet circle drawn tangent to a boss: its centre distance rounds to 1 ulp past r1 + r2.
    let boss = Circle::new(Vec2::new(-0.75, 1.875), 0.8125);
    let fillet = Circle::new(Vec2::new(0.5859769567836768, 2.405633414838367), 0.625);
    for hits in [circle_circle(&boss, &fillet), circle_circle(&fillet, &boss)] {
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!((hits[0].dist(boss.center) - boss.radius).abs() < 1e-9, "{hits:?}");
        assert!((hits[0].dist(fillet.center) - fillet.radius).abs() < 1e-9, "{hits:?}");
    }
    // Touching from outside and from inside at angles all around: rounding lands either side.
    let big = Circle::new(Vec2::new(1.25, -0.5), 1.375);
    for k in 0..360 {
        let a = (k as f64).to_radians();
        let dir = Vec2::new(a.cos(), a.sin());
        for (r, d) in [(0.625, 1.375 + 0.625), (0.4375, 1.375 - 0.4375)] {
            let small = Circle::new(big.center + dir * d, r);
            for hits in [circle_circle(&big, &small), circle_circle(&small, &big)] {
                assert_eq!(hits.len(), 1, "angle {k}°, r {r}: {hits:?}");
                assert!(hits[0].dist(big.center + dir * 1.375) < 1e-6, "angle {k}°, r {r}: {hits:?}");
            }
        }
    }
    // The same kind of tangency far from the origin, where world coordinates carry rounding.
    let base = Vec2::new(2f64.powi(30), 2f64.powi(30));
    let (small, large) = (Circle::new(base, 1.0), Circle::new(base + Vec2::new(3.0, 4.0), 4.0));
    for hits in [circle_circle(&small, &large), circle_circle(&large, &small)] {
        assert_eq!(hits.len(), 1, "far from the origin: {hits:?}");
        assert!(hits[0].dist(base + Vec2::new(0.6, 0.8)) < 1e-6, "far from the origin: {hits:?}");
    }
    // Nearly concentric and touching inside: the radius difference must not be lost to rounding.
    let q = 5.0 * 2f64.powi(-29);
    let (inner, outer) = (Circle::new(Vec2::ZERO, 1.0), Circle::new(Vec2::new(q, 0.0), 1.0 + q));
    for hits in [circle_circle(&inner, &outer), circle_circle(&outer, &inner)] {
        assert_eq!(hits.len(), 1, "touching inside: {hits:?}");
        assert!(hits[0].dist(Vec2::new(-1.0, 0.0)) < 1e-9, "touching inside: {hits:?}");
    }
    // Nearly concentric, one inside the other: no point may be reported off either circle.
    let inner = Circle::new(Vec2::ZERO, 1.0);
    let outer = Circle::new(Vec2::new(2f64.powi(-51), 0.0), 1.0 + 2f64.powi(-50));
    for hits in [circle_circle(&inner, &outer), circle_circle(&outer, &inner)] {
        for p in &hits {
            assert!((p.dist(inner.center) - inner.radius).abs() < 1e-9, "{p:?} is off the inner circle");
            assert!((p.dist(outer.center) - outer.radius).abs() < 1e-9, "{p:?} is off the outer circle");
        }
    }
    // Nearly concentric and crossing just short of tangency: the two close points are real.
    let (inner, outer) = (Circle::new(Vec2::ZERO, 1.0), Circle::new(Vec2::new(2f64.powi(-24), 0.0), 1.0 + 2f64.powi(-24) - 2f64.powi(-52)));
    for hits in [circle_circle(&inner, &outer), circle_circle(&outer, &inner)] {
        assert_eq!(hits.len(), 2, "crossing near tangency: {hits:?}");
        for p in &hits {
            assert!((p.dist(inner.center) - inner.radius).abs() < 1e-9, "{p:?} is off the inner circle");
            assert!((p.dist(outer.center) - outer.radius).abs() < 1e-9, "{p:?} is off the outer circle");
        }
    }
    // A real gap far wider than rounding is a miss, outside and inside (a tenth of a micron), in both orders.
    let left = Circle::new(Vec2::ZERO, 100_000.0);
    for other in [Circle::new(Vec2::new(200_000.00000005, 0.0), 100_000.0), Circle::new(Vec2::new(0.00000005, 0.0), 100_000.00000015)] {
        assert!(circle_circle(&left, &other).is_empty(), "{other:?}");
        assert!(circle_circle(&other, &left).is_empty(), "{other:?}");
    }
}

#[test]
fn small_circle_crossing_a_huge_circle_gives_two_hits() {
    // Radii 1e7 and 1 with centres 1e7 apart: the small circle crosses the large one.
    let big = Circle::new(Vec2::ZERO, 1e7);
    let small = Circle::new(Vec2::new(1e7, 0.0), 1.0);
    for hits in [circle_circle(&big, &small), circle_circle(&small, &big)] {
        assert_eq!(hits.len(), 2, "{hits:?}");
        for p in &hits {
            assert!((p.dist(small.center) - 1.0).abs() < 1e-6, "{p:?} is off the small circle");
            assert!((p.dist(big.center) - 1e7).abs() < 1e-6, "{p:?} is off the big circle");
        }
        assert!(hits[0].dist(hits[1]) > 1.0, "{hits:?}");
    }
    // Touching from outside and from inside is still one tangent point, in both orders.
    for (x, touch) in [(1e7 + 1.0, 1e7), (1e7 - 1.0, 1e7)] {
        let small = Circle::new(Vec2::new(x, 0.0), 1.0);
        for hits in [circle_circle(&big, &small), circle_circle(&small, &big)] {
            assert_eq!(hits.len(), 1, "{hits:?}");
            assert!(hits[0].dist(Vec2::new(touch, 0.0)) < 1e-6, "{hits:?}");
        }
    }
}

#[test]
fn tiny_circle_secants_and_separated_circles() {
    let first = Circle::new(Vec2::ZERO, 1e-9);
    // Both radii and center separation are below the old absolute tolerance.
    let hits = circle_circle(&first, &Circle::new(Vec2::new(5e-10, 0.0), 1e-9));
    assert_eq!(hits.len(), 2);
    let y = (1e-18_f64 - 2.5e-10_f64.powi(2)).sqrt();
    assert!(hits.iter().all(|p| (p.x - 2.5e-10).abs() < 1e-20 && (p.y.abs() - y).abs() < 1e-20), "{hits:?}");
    // A half-nanometre gap is significant relative to these circles.
    assert!(circle_circle(&first, &Circle::new(Vec2::new(2.5e-9, 0.0), 1e-9)).is_empty());
}

#[test]
fn huge_circle_secants_remain_finite() {
    let hits = circle_circle(&Circle::new(Vec2::ZERO, 1e160), &Circle::new(Vec2::new(1e160, 0.0), 1e160));
    assert_eq!(hits.len(), 2);
    assert!(
        hits.iter().all(|p| p.is_finite() && (p.x / 1e160 - 0.5).abs() < 1e-12 && (p.y.abs() / 1e160 - 3.0_f64.sqrt() / 2.0).abs() < 1e-12),
        "{hits:?}"
    );
}

#[test]
fn spline_tessellation_preserves_adjacent_knot_spans_without_duplicate_samples() {
    let a = 0.5_f64;
    let b = f64::from_bits(a.to_bits() + 1);
    let control = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(2.0, 1.0)];
    let spline = Spline { degree: 1, knots: vec![0.0, 0.0, a, b, 1.0, 1.0], control: control.clone(), ..Spline::default() };
    let points = spline.tessellate(0.1);
    assert!(points.windows(2).all(|pair| pair[0] != pair[1]), "duplicate samples: {points:?}");
    for boundary in control {
        assert!(points.contains(&boundary), "missing span boundary {boundary:?}: {points:?}");
    }
}

#[test]
fn spline_interpolates_fit_points() {
    let fit = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 2.0), Vec2::new(3.0, 1.0), Vec2::new(4.0, 4.0), Vec2::new(6.0, 0.0)];
    let s = Spline::from_fit_points(&fit);
    assert!(s.is_valid());
    let pts = s.tessellate(1e-4);
    for f in fit {
        let d = pts.iter().map(|p| p.dist(f)).fold(f64::INFINITY, f64::min);
        assert!(d < 0.05, "fit point {f:?} missed by {d}");
    }
    assert!(s.eval(0.0).near(fit[0], 1e-9));
    assert!(s.eval(s.domain().1).near(fit[4], 1e-9));
}

#[test]
fn closed_spline_is_smooth_at_the_seam() {
    let fit = [Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(4.0, 3.0), Vec2::new(0.0, 3.0)];
    let s = Spline::from_fit_points_closed(&fit);
    assert!(s.is_valid() && s.closed && s.is_periodic());
    assert_eq!(s.fit.len(), 4, "the first fit point is not repeated");
    let (lo, hi) = s.domain();
    assert!(s.eval(lo).near(fit[0], 1e-9) && s.eval(hi).near(fit[0], 1e-9));
    let pts = s.tessellate(1e-4);
    for f in fit {
        assert!(pts.iter().any(|p| p.dist(f) < 0.05), "fit point {f:?} missed");
    }
    // Same tangent leaving and arriving at the seam (an open fit through a repeated point has a corner there).
    let h = 1e-6;
    let out = (s.eval(lo + h) - s.eval(lo)).normalized();
    let back = (s.eval(hi) - s.eval(hi - h)).normalized();
    assert!(out.near(back, 1e-4), "kink at the seam: {out:?} vs {back:?}");
    // A repeated closing point is dropped.
    let mut dup = fit.to_vec();
    dup.push(fit[0]);
    assert_eq!(Spline::from_fit_points_closed(&dup).fit.len(), 4);
}

#[test]
fn periodic_means_the_same_derivative_where_it_closes() {
    // AutoCAD 2024 sets group 70 bit 2 from the curve: its closed fit spline through (0,0)
    // (4,0) (6,3) (1,4), made again without fit data, keeps it with clamped knots; with the
    // second control point moved along the first leg (the same direction, twice as long), or
    // across it by a fraction of its length, it drops it (accoreconsole, `entmake` + `entget`;
    // AutoCAD drops it from 1e-11).
    let control = vec![
        Vec2::new(0.0, 0.0),
        Vec2::new(0.9768273968569969, -0.9075163990404586),
        Vec2::new(4.110440110427768, -0.7122257786209955),
        Vec2::new(7.696509078097733, 3.854015801004462),
        Vec2::new(0.3665121443407813, 5.739691001923484),
        Vec2::new(-1.006890633809635, 0.9354464925559993),
        Vec2::new(0.0, 0.0),
    ];
    let knots = vec![
        0.0,
        0.0,
        0.0,
        0.0,
        4.0,
        7.605551275463989,
        12.70457078905677,
        16.82767641467443,
        16.82767641467443,
        16.82767641467443,
        16.82767641467443,
    ];
    let s = Spline { degree: 3, knots, control, closed: true, ..Spline::default() };
    assert!(s.is_valid() && s.is_periodic() && !s.wraps());
    let leg = s.control[1] - s.control[0];
    let moved = |to: Vec2| {
        let mut m = s.clone();
        m.control[1] = to;
        m
    };
    assert!(!moved(s.control[0] + leg * 2.0).is_periodic(), "the same direction is not enough");
    let across = Vec2::new(-leg.y, leg.x) * 1e-7;
    assert!(!moved(s.control[1] + across).is_periodic());
    // The last two control points moved together: the same derivative, but the ends apart.
    let mut apart = s.clone();
    for c in &mut apart.control[5..] {
        *c += Vec2::new(0.0, 1e-3);
    }
    assert!(!apart.is_periodic(), "the ends must meet");
    assert!(!Spline { closed: false, ..s.clone() }.is_periodic(), "an open spline is not periodic");
    // Control points that wrap round (unclamped knots) are periodic too.
    let w = Spline::fit_with(
        &[Vec2::ZERO, Vec2::new(4.0, 0.0), Vec2::new(2.0, 3.0)],
        true,
        crate::FitOptions { knots: crate::KnotParam::SqrtChord, ..Default::default() },
    );
    assert!(w.wraps() && w.is_periodic());
}

#[test]
fn ellipse_points() {
    let e = Ellipse::full(Vec2::ZERO, Vec2::new(4.0, 0.0), 0.5);
    assert!(e.at_param(PI / 2.0).near(Vec2::new(0.0, 2.0), 1e-9));
    let b = e.bounds();
    assert!((b.width() - 8.0).abs() < 1e-3);
}

#[test]
fn segment_offset() {
    let s = Segment::Arc { arc: Arc::new(Vec2::ZERO, 5.0, 0.0, PI), ccw: true };
    let o = s.offset(1.0).unwrap();
    if let Segment::Arc { arc, .. } = o {
        assert!(close(arc.radius, 4.0));
    } else {
        panic!()
    }
    assert!(s.offset(6.0).is_none());
}

/// A polyline of many fine arcs samples at most the point budget, then draws chords.
#[test]
fn polyline_tessellation_is_bounded() {
    let vertices: Vec<PolyVertex> = (0..3000).map(|i| PolyVertex { bulge: 1.0, ..PolyVertex::new(Vec2::new(f64::from(i) * 1e6, 0.0)) }).collect();
    let pl = Polyline { vertices, closed: false };
    let pts = pl.tessellate(1e-9);
    assert!(pts.len() <= MAX_TESSELLATED_POINTS + 2 * 3000 + 4096, "{}", pts.len());
    assert!(pts.len() > 3000);
    let mut budget = 10;
    assert!(pl.tessellate_within(1e-9, &mut budget).len() <= 4096 + 2 * 3000);
}

#[test]
fn arc_segments_bounded() {
    assert_eq!(arc_segments(0.0, 1.0, 0.1), 1);
    assert!(arc_segments(1e9, TAU, 1e-12) <= 4096);
    assert_eq!(arc_segments(f64::NAN, TAU, 0.1), 1);
}

#[test]
fn ocs_identity_for_z() {
    assert_eq!(Mat4::ocs(Vec3::Z), Mat4::IDENTITY);
    let m = Mat4::ocs(Vec3::new(0.0, 0.0, -1.0));
    let p = m.apply(Vec3::new(1.0, 0.0, 0.0));
    assert!((p.x + 1.0).abs() < 1e-9);
}

#[test]
fn common_tangents_of_two_circles() {
    // Distance from `c` to the infinite line through `p`, `q`.
    let dist = |c: Vec2, p: Vec2, q: Vec2| ((q - p).cross(c - p) / p.dist(q)).abs();
    let (a, b) = (Circle::new(Vec2::ZERO, 10.0), Circle::new(Vec2::new(30.0, 0.0), 4.0));
    let ts = a.common_tangents(&b);
    assert_eq!(ts.len(), 4, "separate circles: 2 outer + 2 inner tangents");
    for (p, q) in &ts {
        assert!(close(p.dist(a.center), 10.0) && close(q.dist(b.center), 4.0));
        assert!(close(dist(a.center, *p, *q), 10.0) && close(dist(b.center, *p, *q), 4.0));
    }
    // Overlapping circles only have the two outer tangents.
    assert_eq!(a.common_tangents(&Circle::new(Vec2::new(12.0, 0.0), 4.0)).len(), 2);
    // Concentric, nested, touching inside, non-finite: none, and no panic.
    assert!(a.common_tangents(&Circle::new(Vec2::ZERO, 3.0)).is_empty());
    assert!(a.common_tangents(&Circle::new(Vec2::new(1.0, 0.0), 3.0)).is_empty());
    assert!(a.common_tangents(&Circle::new(Vec2::new(6.0, 0.0), 4.0)).is_empty());
    assert!(a.common_tangents(&Circle::new(Vec2::new(f64::NAN, 0.0), 4.0)).is_empty());
    assert!(a.common_tangents(&Circle::new(Vec2::new(f64::INFINITY, 0.0), 4.0)).is_empty());
    // A zero-radius circle (a point): the tangents from that point.
    let z = a.common_tangents(&Circle::new(Vec2::new(30.0, 0.0), 0.0));
    assert!(!z.is_empty() && z.iter().all(|(p, q)| close(dist(a.center, *p, *q), 10.0) && q.near(Vec2::new(30.0, 0.0), 1e-9)));
}

#[test]
fn circle_three_points_preserves_large_world_coordinates() {
    // A unit circle near a survey coordinate. The absolute-square formula suffers
    // catastrophic cancellation and returns a center tens of millions of units away.
    let origin = 1.0e12;
    let c = Circle::from_3_points(Vec2::new(origin + 1.0, origin), Vec2::new(origin, origin + 1.0), Vec2::new(origin - 1.0, origin)).unwrap();
    assert!(c.center.near(Vec2::new(origin, origin), 1e-3), "{c:?}");
    assert!((c.radius - 1.0).abs() < 1e-3, "{c:?}");
}

#[test]
fn circle_three_points_accepts_small_valid_triangles() {
    let r = 1.0e-7;
    let c = Circle::from_3_points(Vec2::new(r, 0.0), Vec2::new(0.0, r), Vec2::new(-r, 0.0)).unwrap();
    assert!(c.center.near(Vec2::ZERO, 1e-12), "{c:?}");
    assert!((c.radius - r).abs() < 1e-12, "{c:?}");
    assert!(Circle::from_3_points(Vec2::ZERO, Vec2::new(r, 0.0), Vec2::new(2.0 * r, 0.0)).is_none());
    assert!(Circle::from_3_points(Vec2::ZERO, Vec2::X, Vec2::new(f64::NAN, 0.0)).is_none());
}

#[test]
fn ellipse_bounds_find_analytic_extrema() {
    // A tilted ellipse's extrema generally fall between tessellated samples.
    let center = Vec2::new(7.0, -11.0);
    let e = Ellipse::full(center, Vec2::new(3.0, 4.0), 0.5);
    let bounds = e.bounds();
    let dx = 13.0_f64.sqrt(); // hypot(major.x, minor.x)
    let dy = 18.25_f64.sqrt(); // hypot(major.y, minor.y)
    assert!((bounds.min.x - (center.x - dx)).abs() < 1e-12);
    assert!((bounds.max.x - (center.x + dx)).abs() < 1e-12);
    assert!((bounds.min.y - (center.y - dy)).abs() < 1e-12);
    assert!((bounds.max.y - (center.y + dy)).abs() < 1e-12);
}

#[test]
fn elliptical_arc_bounds_exclude_extrema_outside_the_sweep() {
    let e = Ellipse { center: Vec2::ZERO, major: Vec2::new(3.0, 4.0), ratio: 0.5, start: 0.0, end: PI / 4.0 };
    let bounds = e.bounds();
    assert!((bounds.max.x - 3.0).abs() < 1e-12);
    assert!((bounds.min.x - e.at_param(e.end).x).abs() < 1e-12);
    assert!((bounds.min.y - e.at_param(e.end).y).abs() < 1e-12);
    assert!((bounds.max.y - 18.25_f64.sqrt()).abs() < 1e-12);
}

#[test]
fn polyline_area_is_exact_for_bulge_segments() {
    // One semicircular arc from left to right plus a straight closing edge.
    let mut p = Polyline::from_points(&[Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0)], true);
    p.vertices[0].bulge = 1.0;
    assert!((p.area() - PI / 2.0).abs() < 1e-12, "{}", p.area());
    p.vertices[0].bulge = -1.0;
    assert!((p.area() + PI / 2.0).abs() < 1e-12, "{}", p.area());
}

#[test]
fn polyline_area_is_stable_far_from_the_origin() {
    let o = 1.0e12;
    let p = Polyline::from_points(&[Vec2::new(o, o), Vec2::new(o + 10.0, o), Vec2::new(o + 10.0, o + 10.0), Vec2::new(o, o + 10.0)], true);
    assert!((p.area() - 100.0).abs() < 1e-12, "{}", p.area());
    // An open polyline's measured area retains the implicit straight closing edge.
    let mut open = p;
    open.closed = false;
    assert!((open.area() - 100.0).abs() < 1e-12);
}

#[test]
fn shoelace_preserves_small_polygon_area_at_large_coordinates() {
    let o = 1.0e12;
    let corners = [Vec2::new(o, o), Vec2::new(o + 10.0, o), Vec2::new(o + 10.0, o + 10.0), Vec2::new(o, o + 10.0)];
    assert_eq!(shoelace(&corners).to_bits(), 100.0_f64.to_bits());
    assert_eq!(shoelace(&corners.iter().rev().copied().collect::<Vec<_>>()).to_bits(), (-100.0_f64).to_bits());
}

#[test]
fn near_tangent_long_line_does_not_invent_a_circle_hit() {
    let c = Circle::new(Vec2::ZERO, 1.0);
    let far = 1.0e8;
    let outside = Line::new(Vec2::new(-far, 1.0 + 1e-9), Vec2::new(far, 1.0 + 1e-9));
    assert!(line_circle(&outside, &c).is_empty());
    let tangent = Line::new(Vec2::new(-far, 1.0), Vec2::new(far, 1.0));
    let hits = line_circle(&tangent, &c);
    assert_eq!(hits.len(), 1);
    assert!(hits[0].0.near(Vec2::new(0.0, 1.0), 1e-9));
}

#[test]
fn long_secant_keeps_both_intersections() {
    let c = Circle::new(Vec2::ZERO, 2.0);
    let l = Line::new(Vec2::new(-1.0e8, 0.0), Vec2::new(1.0e8, 0.0));
    let hits = line_circle(&l, &c);
    assert_eq!(hits.len(), 2);
    assert!(hits[0].0.near(Vec2::new(-2.0, 0.0), 1e-8), "{hits:?}");
    assert!(hits[1].0.near(Vec2::new(2.0, 0.0), 1e-8), "{hits:?}");
}

#[test]
fn open_polyline_centroid_ignores_last_bulge() {
    let pts = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0)];
    let mut pl = Polyline::from_points(&pts, false);
    let before = pl.centroid().unwrap();
    pl.vertices[2].bulge = 1.0;
    let after = pl.centroid().unwrap();
    assert!(before.near(after, 1e-9), "{before:?} -> {after:?}");
}

#[test]
fn tiny_arc_sweep_is_not_a_full_circle() {
    for x in [0.0, 1.0, 5.5] {
        assert!(close(ccw_sweep(x, x), TAU));
    }
    assert!((ccw_sweep(0.0, 5e-10) - 5e-10).abs() < 1e-15, "{}", ccw_sweep(0.0, 5e-10));
    let a = Arc::new(Vec2::new(0.0, 0.0), 1e6, 0.0, 5e-10);
    assert!((a.len() - 5e-4).abs() < 1e-6, "{}", a.len());
    assert!(a.contains_angle(2.5e-10));
    assert!(!a.contains_angle(1.0));
    assert!(a.mid_point().near(Vec2::new(1e6, 0.0), 1e-2));
}

/// `Ellipse::closest` is exact through craft-conic: from just off the major axis, far from the
/// origin, the nearest point is the off-axis foot `(2, √3)`, not a point of the tessellated curve.
#[test]
fn ellipse_closest_is_the_exact_foot_far_from_the_origin() {
    let e = Ellipse::full(Vec2::new(3.0e6, -2.0e6), Vec2::new(4.0, 0.0), 0.5);
    let got = e.closest(e.center + Vec2::new(1.5, 1e-20)) - e.center;
    assert!((got.x - 2.0).abs() < 1e-8 && (got.y.abs() - 3f64.sqrt()).abs() < 1e-8, "{got:?}");
}

/// A degenerate ellipse (zero ratio, a flat segment) still gives the nearest point of its
/// tessellated curve, which craft-conic leaves to the app.
#[test]
fn a_degenerate_ellipse_falls_back_to_its_tessellated_curve() {
    let e = Ellipse::full(Vec2::new(10.0, 10.0), Vec2::new(4.0, 0.0), 0.0);
    let got = e.closest(Vec2::new(11.0, 15.0));
    assert!(got.is_finite() && (got.y - 10.0).abs() < 1e-9 && (got.x - 11.0).abs() < 1e-2, "{got:?}");
}

#[test]
fn polyline_analytical_moments_circle_semicircle_flat_bulge_and_far_origin() {
    let r = 3.0_f64;
    let circle =
        Polyline { vertices: vec![PolyVertex::with_bulge(Vec2::new(r, 0.0), 1.0), PolyVertex::with_bulge(Vec2::new(-r, 0.0), 1.0)], closed: true };
    let cm = circle.moments(Vec2::ZERO);
    assert!((cm.area - PI * r * r).abs() < 1e-12);
    assert!((cm.ixx - PI * r.powi(4) / 4.0).abs() < 1e-11);
    assert!((cm.iyy - PI * r.powi(4) / 4.0).abs() < 1e-11);
    assert!(cm.ixy.abs() < 1e-11);

    let semi = Polyline { vertices: vec![PolyVertex::with_bulge(Vec2::new(r, 0.0), 1.0), PolyVertex::new(Vec2::new(-r, 0.0))], closed: true };
    let sm = semi.moments(Vec2::ZERO);
    assert!((sm.area - 0.5 * PI * r * r).abs() < 1e-12);
    let cy = sm.mx / sm.area;
    assert!((cy - 4.0 * r / (3.0 * PI)).abs() < 1e-12, "cy={cy}");

    // Very flat bulge (< 1e-3 sweep -> cancellation-free Gauss-Legendre cap beats `theta - sin(theta)`).
    let flat = Polyline { vertices: vec![PolyVertex::with_bulge(Vec2::new(-1.0, 0.0), 1e-4), PolyVertex::new(Vec2::new(1.0, 0.0))], closed: true };
    let fm = flat.moments(Vec2::new(-1.0, 0.0));
    assert!((fm.area - 0.000_133_333_333_600_000_02).abs() < 1e-16, "fm.area={}", fm.area);
    assert!((fm.area - flat.area()).abs() < 1e-12, "area diff: {} vs {}", fm.area, flat.area());

    // Survey coordinates (1e6, 2e6) keep full precision relative to local origin.
    let shift = Vec2::new(1_000_000.0, 2_000_000.0);
    let far_circle = Polyline { vertices: circle.vertices.iter().map(|v| PolyVertex::with_bulge(v.p + shift, v.bulge)).collect(), closed: true };
    let far = far_circle.moments(shift);
    assert!((far.area - PI * r * r).abs() < 1e-12);
    assert!((far.ixx - PI * r.powi(4) / 4.0).abs() < 1e-11);
    assert!((far.iyy - PI * r.powi(4) / 4.0).abs() < 1e-11);

    // Shallow circular caps around 1e-8 and across the 0.5-rad GL8 / analytical transition stay consistent.
    for bulge in [2.5e-9_f64, 0.000_249_75, 0.000_250_25, 0.125_3, 0.125_8] {
        let cap =
            Polyline { vertices: vec![PolyVertex::with_bulge(Vec2::new(-1.0, 0.0), bulge), PolyVertex::new(Vec2::new(1.0, 0.0))], closed: true };
        let origin = Vec2::ZERO;
        let m = cap.moments(origin);
        assert!(m.area > 0.0, "bulge={bulge} area={}", m.area);
        assert!((m.area - cap.area()).abs() <= 1e-13 * m.area.max(1.0), "bulge={bulge} moments={} poly={}", m.area, cap.area());
        let cy = m.mx / m.area;
        assert!(cy < 0.0 && cy > -bulge * 2.0, "bulge={bulge} centroid y={cy} should be below chord");
        assert!(m.ixx > 0.0 && m.iyy > 0.0, "bulge={bulge} ixx={} iyy={}", m.ixx, m.iyy);
    }
    // Directly compare sweep just below (0.499) vs above (0.501) and verify exact analytical agreement at 0.001001.
    let bulge_001 = (0.001_001_f64 / 4.0).tan();
    let cap_001 =
        Polyline { vertices: vec![PolyVertex::with_bulge(Vec2::new(-1.0, 0.0), bulge_001), PolyVertex::new(Vec2::new(1.0, 0.0))], closed: true };
    let m_001 = cap_001.moments(Vec2::ZERO);
    // Exact chord midpoint moments for a thin cap of sweep θ ≈ 0.001001, half-chord w = 1:
    // sag = bulge_001 ≈ 2.5025e-4, cy ≈ -0.4 * sag ≈ -1.001e-4, Ixx_mid ≈ (32/105) * sag^3 ≈ 4.78e-12.
    let cy_001 = m_001.mx / m_001.area;
    assert!((cy_001 + 1.001e-4).abs() < 1e-7, "cy_001={cy_001}");
    assert!((m_001.ixx - 4.776e-12).abs() < 1e-13, "ixx_001={}", m_001.ixx);

    // Exact analytical check on the two bulges straddling the 0.5-rad GL8 / analytical switch (0.1253 and 0.1258).
    for bulge in [0.125_3_f64, 0.125_8] {
        let cap =
            Polyline { vertices: vec![PolyVertex::with_bulge(Vec2::new(-1.0, 0.0), bulge), PolyVertex::new(Vec2::new(1.0, 0.0))], closed: true };
        let m = cap.moments(Vec2::ZERO);
        let t = 4.0 * bulge.atan();
        let r = (1.0 + bulge * bulge) / (2.0 * bulge);
        let h_c = (1.0 - bulge * bulge) / (2.0 * bulge);
        let area_ex = 0.5 * r * r * (t - t.sin());
        let d_ex = 4.0 * r * (0.5 * t).sin().powi(3) / (3.0 * (t - t.sin()));
        let cy_ex = -(d_ex - h_c);
        let ix_center = (r.powi(4) / 8.0) * (t + t.sin()) - 0.5 * h_c.powi(3);
        let ixx_ex = ix_center - 2.0 * h_c * area_ex * d_ex + h_c * h_c * area_ex;
        assert!((m.area - area_ex).abs() < 1e-12 * area_ex, "bulge={bulge} area diff");
        assert!((m.mx / m.area - cy_ex).abs() < 1e-11, "bulge={bulge} cy diff");
        assert!((m.ixx - ixx_ex).abs() < 1e-10 * ixx_ex, "bulge={bulge} ixx={} expected={ixx_ex}", m.ixx);
    }

    // Far-coordinate loop with distant origin still keeps area and shifted moments accurate.
    let far_shift = Vec2::new(1e7, 2e7);
    let far_origin_circle =
        Polyline { vertices: circle.vertices.iter().map(|v| PolyVertex::with_bulge(v.p + far_shift, v.bulge)).collect(), closed: true };
    let fm_zero = far_origin_circle.moments(Vec2::ZERO);
    assert!((fm_zero.area - PI * r * r).abs() < 1e-12, "area drifted under far origin: {}", fm_zero.area);
    let cx_zero = fm_zero.my / fm_zero.area;
    let cy_zero = fm_zero.mx / fm_zero.area;
    assert!((cx_zero - far_shift.x).abs() < 1e-5 && (cy_zero - far_shift.y).abs() < 1e-5);
}
