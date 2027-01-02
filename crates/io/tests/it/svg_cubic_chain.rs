//! A path of several cubic Béziers in a row imports as those curves: each span of the spline is
//! the Bézier the path gives, not a smoother curve past the same control points.

use cadcraft_doc::EntityKind;
use cadcraft_geom::{Spline, Vec2};
use cadcraft_io::read;

fn bezier(p: &[Vec2], t: f64) -> Vec2 {
    let u = 1.0 - t;
    p[0] * (u * u * u) + p[1] * (3.0 * u * u * t) + p[2] * (3.0 * u * t * t) + p[3] * (t * t * t)
}

/// A 100 mm square drawing with one path, whose user units are millimetres.
fn svg_of(path: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="{path}"/></svg>"#)
}

/// The splines of a 100 mm square drawing with one path, whose user units are millimetres.
fn splines(path: &str) -> Vec<Spline> {
    let d = read(svg_of(path).as_bytes(), "a.svg").unwrap();
    d.model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Spline(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

/// Each span of `spline` against the Bézier of four of `points` (the path's, SVG's y down) at the
/// same fraction of the way.
#[track_caller]
fn follows(spline: &Spline, points: &[(f64, f64)]) {
    let points: Vec<Vec2> = points.iter().map(|&(x, y)| Vec2::new(x, 100.0 - y)).collect();
    let spans = (points.len() - 1) / 3;
    let (lo, hi) = spline.domain();
    assert!(spline.is_valid(), "{spline:?}");
    for k in 0..spans {
        for i in 0..=20 {
            let t = f64::from(i) / 20.0;
            let exact = bezier(&points[3 * k..=3 * k + 3], t);
            let found = spline.eval(lo + (hi - lo) * (k as f64 + t) / spans as f64);
            assert!(found.dist(exact) < 1e-9, "curve {k} at {t}: {found:?}, not {exact:?}");
        }
    }
}

#[test]
fn a_chain_of_cubics_imports_as_those_cubics() {
    let found = splines("M 0 50 C 10 20 20 20 30 50 C 40 80 50 80 60 50 C 65 30 75 30 90 50");
    assert_eq!(found.len(), 1);
    let points =
        [(0.0, 50.0), (10.0, 20.0), (20.0, 20.0), (30.0, 50.0), (40.0, 80.0), (50.0, 80.0), (60.0, 50.0), (65.0, 30.0), (75.0, 30.0), (90.0, 50.0)];
    follows(&found[0], &points);
    assert!(found[0].is_bezier_chain(), "{:?}", found[0].knots);
}

#[test]
fn smooth_and_quadratic_commands_chain_the_same_way() {
    // `S` mirrors the control before it; `Q` and `T` are cubics with their controls two thirds of
    // the way to the quadratic's.
    let found = splines("M 0 50 C 10 20 20 20 30 50 S 50 80 60 50");
    assert_eq!(found.len(), 1);
    follows(&found[0], &[(0.0, 50.0), (10.0, 20.0), (20.0, 20.0), (30.0, 50.0), (40.0, 80.0), (50.0, 80.0), (60.0, 50.0)]);
    let found = splines("M 0 50 Q 15 20 30 50 T 60 50");
    assert_eq!(found.len(), 1);
    follows(&found[0], &[(0.0, 50.0), (10.0, 30.0), (20.0, 30.0), (30.0, 50.0), (40.0, 70.0), (50.0, 70.0), (60.0, 50.0)]);
}

#[test]
fn a_corner_between_cubics_and_one_cubic_alone_keep_their_shape() {
    let path = "M 0 50 C 10 20 20 20 30 50 C 30 80 60 80 60 50 Z";
    let found = splines(path);
    assert_eq!(found.len(), 1);
    follows(&found[0], &[(0.0, 50.0), (10.0, 20.0), (20.0, 20.0), (30.0, 50.0), (30.0, 80.0), (60.0, 80.0), (60.0, 50.0)]);
    // The `Z` closes the path with a line from where the curves end back to where they start.
    let d = read(svg_of(path).as_bytes(), "a.svg").unwrap();
    let closing: Vec<_> = d
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::LwPolyline(p) => Some(p.vertices.iter().map(|v| v.p).collect::<Vec<_>>()),
            _ => None,
        })
        .collect();
    assert_eq!(closing.len(), 1, "{closing:?}");
    assert!(closing[0].first().is_some_and(|p| p.near(Vec2::new(60.0, 50.0), 1e-9)), "{closing:?}");
    assert!(closing[0].last().is_some_and(|p| p.near(Vec2::new(0.0, 50.0), 1e-9)), "{closing:?}");
    let found = splines("M 0 50 C 10 20 20 20 30 50");
    follows(&found[0], &[(0.0, 50.0), (10.0, 20.0), (20.0, 20.0), (30.0, 50.0)]);
}

const CHAIN: &str = "M 0 50 C 10 20 20 20 30 50 C 40 80 50 80 60 50 C 65 30 75 30 90 50";
const CHAIN_POINTS: [(f64, f64); 10] =
    [(0.0, 50.0), (10.0, 20.0), (20.0, 20.0), (30.0, 50.0), (40.0, 80.0), (50.0, 80.0), (60.0, 50.0), (65.0, 30.0), (75.0, 30.0), (90.0, 50.0)];

/// The imported chain saved as `name` and opened again is still those three curves.
#[track_caller]
fn saved_and_reopened(name: &str) {
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="{CHAIN}"/></svg>"#);
    let d = read(svg.as_bytes(), "a.svg").unwrap();
    cadcraft_io::dwg_worker::allow_in_process();
    let back = read(&cadcraft_io::write(&d, name).unwrap(), name).unwrap();
    let found = back.model.iter().find_map(|e| match &e.kind {
        EntityKind::Spline(s) => Some(s.clone()),
        _ => None,
    });
    let found = found.expect("a spline");
    follows(&found, &CHAIN_POINTS);
    assert!(found.is_bezier_chain(), "{:?}", found.knots);
}

#[test]
fn the_imported_chain_survives_dxf() {
    saved_and_reopened("a.dxf");
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn the_imported_chain_survives_dwg() {
    saved_and_reopened("a.dwg");
}

#[test]
fn the_imported_chain_splits_at_a_join_and_inside_a_curve() {
    let spline = splines(CHAIN).remove(0);
    for t in [1.0, 1.4] {
        let (before, after) = spline.split_at(t).unwrap();
        for i in 0..=30 {
            let u = f64::from(i) / 10.0;
            let part = if u <= t { &before } else { &after };
            assert!(part.eval(u).dist(spline.eval(u)) < 1e-9, "split at {t}, parameter {u}");
        }
    }
}
