//! A run's true shape as SVG path data: `A` for arcs of circles and ellipses, `C` for cubics.

use cadcraft_geom::{PI, Vec2};
use cadcraft_render::{Curve, CurvePiece};
use craft_svg::write::num;
use std::fmt::Write as _;

/// The `d` attribute of `curve`, `at` being where a list point goes on the page (which has y
/// down) and `dp` the decimals of a polyline's points. `None` when a number isn't finite.
pub(crate) fn path(curve: &Curve, at: impl Fn(Vec2) -> [f64; 2], dp: usize) -> Option<String> {
    // A viewer finds an arc's centre from its ends and radii, which needs more digits than
    // drawing a point does.
    let dp = (dp + 3).min(15);
    let mut d = String::new();
    let put = |d: &mut String, command: &str, values: &[f64]| {
        if !values.iter().all(|v| v.is_finite()) {
            return None;
        }
        d.push_str(command);
        for (i, v) in values.iter().enumerate() {
            if i > 0 {
                d.push(' ');
            }
            write!(d, "{}", num(*v, dp)).ok()?;
        }
        Some(())
    };
    put(&mut d, "M", &at(curve.from))?;
    let count = curve.pieces.len();
    for (i, piece) in curve.pieces.iter().enumerate() {
        match *piece {
            // The closing command draws a last straight side back to the start.
            CurvePiece::Line(q) if curve.closed && i + 1 == count && q.dist(curve.from) <= 1e-9 * (1.0 + q.len()) => {}
            CurvePiece::Line(q) => put(&mut d, "L", &at(q))?,
            CurvePiece::Cubic(a, b, q) => {
                let ([ax, ay], [bx, by], [x, y]) = (at(a), at(b), at(q));
                put(&mut d, "C", &[ax, ay, bx, by, x, y])?;
            }
            CurvePiece::Arc { center, u, v, start, sweep } => {
                // The principal axes of the ellipse with conjugate half-diameters `u` and `v`.
                let t = 0.5 * (2.0 * u.dot(v)).atan2(u.dot(u) - v.dot(v));
                let (sin, cos) = t.sin_cos();
                let (major, minor) = (u * cos + v * sin, v * cos - u * sin);
                let (rx, ry) = (major.len(), minor.len());
                // Turned the other way on the page, whose y runs down. A circle has no direction.
                let turn = if rx - ry <= 1e-12 * rx { 0.0 } else { -major.y.atan2(major.x) * 180.0 / PI };
                // Counter-clockwise in the drawing is the negative direction on the page.
                let flag = if sweep * u.cross(v) > 0.0 { "0" } else { "1" };
                let parts = piece.segments();
                let step = sweep / parts as f64;
                for k in 1..=parts {
                    let (sin, cos) = (start + step * k as f64).sin_cos();
                    let [x, y] = at(center + u * cos + v * sin);
                    let large = if step.abs() > PI { "1" } else { "0" };
                    // Of a half turn the ends are opposite each other, where the centre a viewer
                    // finds moves by the square root of any rounding. Radii a hair short make it
                    // scale them up to the ends and put the centre half way between (SVG F.6.6).
                    // Both by the same factor: the scaling keeps their ratio, so it must be right.
                    // The ends are off by the last digit written, or by what their numbers hold.
                    let rounding = (2.0 * 10f64.powi(-(dp as i32))).max(16.0 * f64::EPSILON * center.x.abs().max(center.y.abs()));
                    let short = if (step.abs() - PI).abs() < 1e-6 { (rounding / rx.min(ry)).min(0.5) } else { 0.0 };
                    put(&mut d, "A", &[rx * (1.0 - short), ry * (1.0 - short), turn])?;
                    write!(d, " {large} {flag} ").ok()?;
                    put(&mut d, "", &[x, y])?;
                }
            }
        }
    }
    if curve.closed {
        d.push('Z');
    }
    Some(d)
}
