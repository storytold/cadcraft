//! Midpoint, Quadrant, Perpendicular and Tangent snaps on elliptical arcs and splines (#332).

use cadcraft_doc::{EntityKind, Space};
use cadcraft_engine::Session;
use cadcraft_engine::snap::{self, mode};
use cadcraft_geom::Vec2;

fn last(s: &Session) -> EntityKind {
    s.doc().unwrap().model.iter().last().map(|e| e.kind.clone()).unwrap()
}

/// The snap of `modes` near `p` (a hair off it, inside a 0.3 aperture).
fn snap_at(s: &Session, p: Vec2, modes: u32, base: Option<Vec2>) -> Option<(Vec2, u32)> {
    snap::osnap(s.doc().unwrap(), &Space::Model, p + Vec2::new(0.03, -0.02), 0.3, modes, base, false).map(|h| (h.point, h.mode))
}

/// A quarter of an ellipse (semi-axes 4 and 2) from (4,0) to (0,2), typed at the command line.
fn quarter_ellipse() -> Session {
    let mut s = Session::new();
    s.cmdline("ellipse a c 0,0 4,0 2 0 90").unwrap();
    assert!(s.running.is_none());
    let EntityKind::Ellipse(e) = last(&s) else { panic!("no elliptical arc") };
    assert!((e.end - e.start - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{e:?}");
    s
}

#[test]
fn elliptical_arc_midpoint_and_quadrants() {
    let s = quarter_ellipse();
    // The midpoint by length: both halves of the arc as long.
    let (m, k) = along_quarter(&s, mode::MID, None).expect("a midpoint");
    assert_eq!(k, mode::MID);
    assert!(((m.x / 4.0).powi(2) + (m.y / 2.0).powi(2) - 1.0).abs() < 1e-9, "on the ellipse: {m:?}");
    let len = |a: f64, b: f64| {
        (0..10_000)
            .map(|i| {
                let t = |j: f64| a + (b - a) * j / 10_000.0;
                let p = |t: f64| Vec2::new(4.0 * t.cos(), 2.0 * t.sin());
                p(t(i as f64)).dist(p(t(i as f64 + 1.0)))
            })
            .sum::<f64>()
    };
    let tm = (m.y / 2.0).atan2(m.x / 4.0);
    assert!((len(0.0, tm) - len(tm, std::f64::consts::FRAC_PI_2)).abs() < 1e-4);
    // Quadrants: the two the arc passes through, not the far ones.
    assert_eq!(snap_at(&s, Vec2::new(4.0, 0.0), mode::QUA, None).map(|h| h.0), Some(Vec2::new(4.0, 0.0)));
    assert!(snap_at(&s, Vec2::new(0.0, 2.0), mode::QUA, None).is_some_and(|h| h.0.near(Vec2::new(0.0, 2.0), 1e-9)));
    assert_eq!(snap_at(&s, Vec2::new(-4.0, 0.0), mode::QUA, None), None);
    assert_eq!(snap_at(&s, Vec2::new(0.0, -2.0), mode::QUA, None), None);
}

/// The first snap of `modes` (from `base`) met while moving the cursor along the quarter ellipse.
fn along_quarter(s: &Session, modes: u32, base: Option<Vec2>) -> Option<(Vec2, u32)> {
    (0..=200).find_map(|k| {
        let a = std::f64::consts::FRAC_PI_2 * f64::from(k) / 200.0;
        snap_at(s, Vec2::new(4.0 * a.cos(), 2.0 * a.sin()), modes, base)
    })
}

fn on_quarter(p: Vec2) -> bool {
    p.x >= -1e-9 && p.y >= -1e-9 && ((p.x / 4.0).powi(2) + (p.y / 2.0).powi(2) - 1.0).abs() < 1e-9
}

#[test]
fn elliptical_arc_perpendicular_and_tangent_from_a_base_point() {
    let s = quarter_ellipse();
    // Tangent from (6,1): the line from the base is perpendicular to the ellipse's normal
    // (the gradient of x²/16 + y²/4) where it touches.
    let base = Vec2::new(6.0, 1.0);
    let (q, m) = along_quarter(&s, mode::TAN, Some(base)).expect("a tangent point on the arc");
    assert_eq!(m, mode::TAN);
    assert!(on_quarter(q) && Vec2::new(q.x / 16.0, q.y / 4.0).dot(q - base).abs() < 1e-9, "{q:?}");
    // The same tangent at a prompt that resolves deferred snaps (CIRCLE's 3P points, #1512).
    let h = snap::osnap(s.doc().unwrap(), &Space::Model, q, 0.3, mode::TAN, Some(base), true).expect("tangent at a deferred prompt");
    assert!(h.mode == mode::TAN && h.deferred.is_none() && h.point.near(q, 1e-9), "{h:?}");
    // Perpendicular from (10,10): the line from the base runs along the normal.
    let base = Vec2::new(10.0, 10.0);
    let (q, m) = along_quarter(&s, mode::PER, Some(base)).expect("a perpendicular foot on the arc");
    assert_eq!(m, mode::PER);
    assert!(on_quarter(q) && Vec2::new(q.x / 16.0, q.y / 4.0).cross(q - base).abs() < 1e-6, "{q:?}");
    // The other tangent from (6,1) touches the ellipse below the axis, off the arc.
    assert!((0..=200).all(|k| {
        let a = -std::f64::consts::FRAC_PI_2 * f64::from(k) / 200.0;
        snap_at(&s, Vec2::new(4.0 * a.cos(), 2.0 * a.sin()), mode::TAN, Some(Vec2::new(6.0, 1.0))).is_none_or(|(p, _)| on_quarter(p))
    }));
}

#[test]
fn spline_midpoint_perpendicular_and_tangent() {
    let mut s = Session::new();
    // A symmetric arch through (0,0), (2,2), (4,0).
    s.cmdline("spline 0,0 2,2 4,0").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    let EntityKind::Spline(sp) = last(&s) else { panic!("no spline") };
    let top = sp.eval({
        let (lo, hi) = sp.domain();
        (lo + hi) / 2.0
    });
    assert!((top.x - 2.0).abs() < 1e-9, "{top:?}");
    let (m, k) = snap_at(&s, top, mode::MID, None).expect("a midpoint");
    assert_eq!(k, mode::MID);
    assert!(m.near(top, 1e-6), "{m:?} vs {top:?}");
    // Perpendicular from straight below the top: the top.
    let (p, k) = snap_at(&s, top, mode::PER, Some(Vec2::new(2.0, -5.0))).expect("a perpendicular foot");
    assert_eq!(k, mode::PER);
    assert!(p.near(top, 1e-6), "{p:?}");
    // Tangent from above the top: the line touches the arch where it runs straight at the base.
    let base = Vec2::new(2.0, top.y + 1.0);
    let (lo, hi) = sp.domain();
    let mut hit = None;
    for i in 0..=400 {
        let q = sp.eval(lo + (hi - lo) * i as f64 / 400.0);
        if let Some(h) = snap_at(&s, q, mode::TAN, Some(base)) {
            hit = Some(h);
            break;
        }
    }
    let (q, k) = hit.expect("a tangent point");
    assert_eq!(k, mode::TAN);
    let i = (0..=10_000).map(|i| lo + (hi - lo) * i as f64 / 10_000.0).min_by(|a, b| sp.eval(*a).dist(q).total_cmp(&sp.eval(*b).dist(q))).unwrap();
    let d = (sp.eval(i + 1e-6) - sp.eval(i - 1e-6)).normalized();
    assert!(d.cross((q - base).normalized()).abs() < 1e-3, "the line from the base runs along the curve at {q:?}");
}

#[test]
fn perpendicular_from_an_arcs_center_stays_on_the_arc() {
    // From the center of an arc every point is perpendicular: the one under the cursor, never a
    // point of its circle outside the sweep.
    let mut s = Session::new();
    s.execute("arc", &serde_json::json!({"center": [0, 0], "radius": 10, "start": 90, "end": 180})).unwrap();
    let hit = snap::osnap(s.doc().unwrap(), &Space::Model, Vec2::new(-6.0, 8.0), 0.3, mode::PER, Some(Vec2::ZERO), false);
    let (p, m) = hit.map(|h| (h.point, h.mode)).expect("a perpendicular on the arc");
    assert_eq!(m, mode::PER);
    assert!(p.near(Vec2::new(-6.0, 8.0), 1e-9), "{p:?}");
}

#[test]
fn perpendicular_to_a_ray_needs_the_cursor_on_the_ray() {
    // A ray along +X from the origin: behind its start the cursor is over nothing.
    let mut s = Session::new();
    s.execute("ray", &serde_json::json!({"base": [0, 0], "through": [10, 0]})).unwrap();
    let d = s.doc().unwrap();
    let base = Some(Vec2::new(5.0, 3.0));
    assert_eq!(snap::osnap(d, &Space::Model, Vec2::new(-2.0, 0.0), 0.5, mode::PER, base, false), None);
    // Over the ray, the foot is found.
    let hit = snap::osnap(d, &Space::Model, Vec2::new(2.0, 0.0), 0.5, mode::PER, base, false).expect("the foot on the ray");
    assert!(hit.point.near(Vec2::new(5.0, 0.0), 1e-9), "{hit:?}");
}

#[test]
fn spline_exact_nearest_and_intersection_snaps() {
    let mut s = Session::new();
    s.execute("spline", &serde_json::json!({"fit": [[0, 0], [3, 4], [6, -2], [10, 1]]})).unwrap();
    s.execute("spline", &serde_json::json!({"fit": [[0, 2], [4, -1], [8, 3], [10, -1]]})).unwrap();
    s.execute("line", &serde_json::json!({"points": [[-1, 1], [11, 1]]})).unwrap();
    s.execute("circle", &serde_json::json!({"center": [5, 1], "radius": 3})).unwrap();
    let d = s.doc().unwrap();

    // Exact nearest snap on the first spline.
    let sp0 = match &d.model.iter().next().unwrap().kind {
        EntityKind::Spline(sp) => sp.clone(),
        _ => panic!("expected spline"),
    };
    let expected_nea = sp0.closest(Vec2::new(3.0, 4.3)).unwrap();
    let nea = snap::osnap(d, &Space::Model, Vec2::new(3.0, 4.3), 1.0, mode::NEA, None, false).expect("NEA snap");
    assert_eq!(nea.mode, mode::NEA);
    assert!(nea.point.near(expected_nea, 1e-10), "{nea:?} vs {expected_nea:?}");

    // Exact INT between spline and line near first y=1 crossing.
    let expected_line_int = sp0.intersect_line(&cadcraft_geom::Line::new(Vec2::new(-1.0, 1.0), Vec2::new(11.0, 1.0)), false)[1].1;
    let hi_line = snap::osnap(d, &Space::Model, expected_line_int + Vec2::new(0.05, -0.05), 0.5, mode::INT, None, false).expect("spline-line INT");
    assert_eq!(hi_line.mode, mode::INT);
    assert!(hi_line.point.near(expected_line_int, 1e-10), "{hi_line:?}");

    // Exact INT between two splines.
    let sp1 = match &d.model.iter().nth(1).unwrap().kind {
        EntityKind::Spline(sp) => sp.clone(),
        _ => panic!("expected spline"),
    };
    let expected_sp_int = sp0.intersect_spline(&sp1)[0].2;
    let hi_sp = snap::osnap(d, &Space::Model, expected_sp_int + Vec2::new(0.04, 0.04), 0.5, mode::INT, None, false).expect("spline-spline INT");
    assert_eq!(hi_sp.mode, mode::INT);
    assert!(hi_sp.point.near(expected_sp_int, 1e-9), "{hi_sp:?}");

    // Horizontal XLINE at x = 2e16 crossing a vertical spline near x = 2e16 (adding base + dir would round away).
    let mut s2 = Session::new();
    let big_x = 2.0e16_f64;
    s2.execute("spline", &serde_json::json!({"control": [[big_x, -10.0], [big_x, 10.0]], "degree": 1})).unwrap();
    s2.execute("xline", &serde_json::json!({"base": [big_x, 0.0], "through": [big_x + 1e12, 0.0]})).unwrap();
    let d2 = s2.doc().unwrap();
    let hit_big = snap::osnap(d2, &Space::Model, Vec2::new(big_x, 0.1), 1.0, mode::INT, None, false).expect("XLINE at 2e16 INT");
    assert_eq!(hit_big.mode, mode::INT);
    assert!(hit_big.point.near(Vec2::new(big_x, 0.0), 1e-6), "{hit_big:?}");

    // INT must respect segment bounds while APP finds the apparent extension intersection.
    let mut s3 = Session::new();
    s3.execute("spline", &serde_json::json!({"control": [[0.0, -1.0], [0.0, 1.0]], "degree": 1})).unwrap();
    s3.execute("line", &serde_json::json!({"points": [[0.15, 0.0], [0.25, 0.0]]})).unwrap();
    let d3 = s3.doc().unwrap();
    assert!(snap::osnap(d3, &Space::Model, Vec2::ZERO, 0.1, mode::INT, None, false).is_none());
    let app_hit = snap::osnap(d3, &Space::Model, Vec2::ZERO, 0.1, mode::APP, None, false).expect("APP extension");
    assert_eq!(app_hit.mode, mode::APP);
    assert!(app_hit.point.near(Vec2::ZERO, 1e-9), "{app_hit:?}");
}

/// Splines that run side by side past the cursor take all the work one snap may do; the crossing of
/// two others there is still found.
#[test]
fn intersection_snap_past_many_splines_side_by_side_still_finds_a_crossing() {
    let mut s = Session::new();
    let mut spline = |control: serde_json::Value| s.execute("spline", &serde_json::json!({ "control": control, "degree": 3 })).unwrap();
    for i in 0..100 {
        let y = 1e-3 * f64::from(i);
        spline(serde_json::json!([[-50, y], [-20, 30.0 + y], [20, -30.0 + y], [50, y]]));
    }
    let at = Vec2::new(0.6, 0.6);
    for side in [-0.1, 0.1] {
        spline(serde_json::json!([[at.x - 0.1, at.y - side], [at.x - 0.05, at.y], [at.x + 0.05, at.y], [at.x + 0.1, at.y + side]]));
    }
    let hit = snap::osnap(s.doc().unwrap(), &Space::Model, Vec2::new(0.5, 0.5), 1.0, mode::INT, None, false).expect("INT snap");
    assert!(hit.point.near(at, 1e-3), "{hit:?}");
}
