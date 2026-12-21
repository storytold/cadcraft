use super::draw::clip_infinite;
use super::{Bounds2, CadApp, Shape, Stroke, Tokens, Vec2, Xf};

/// Grid spacing adapted to the zoom: multiply the unit until lines are at least `min_px` apart.
fn adaptive(unit: f64, scale: f64, min_px: f64) -> f64 {
    let mut u = unit.max(1e-12);
    let mut guard = 0;
    while u * scale < min_px && guard < 40 {
        u *= 5.0;
        guard += 1;
    }
    u
}

/// Index ranges of the grid lines inside `wb` for line spacing `minor`, or `None` when there would be
/// 2000 lines or more along an axis. The span is computed with checked arithmetic: a huge view
/// saturates the float-to-integer casts at the i64 limits, and subtracting those would overflow.
fn grid_index_ranges(wb: &Bounds2, minor: f64) -> Option<((i64, i64), (i64, i64))> {
    let range = |lo: f64, hi: f64| {
        let a = (lo / minor).floor() as i64;
        let b = (hi / minor).ceil() as i64;
        b.checked_sub(a).filter(|n| *n < 2000).map(|_| (a, b))
    };
    Some((range(wb.min.x, wb.max.x)?, range(wb.min.y, wb.max.y)?))
}

/// The snap-frame grid lines across `gb` (end points, and whether the line is a major one): lines
/// of constant x, then of constant y. Each family is thinned on its own (five times the spacing at
/// a time) when it would hold 2000 lines or more, as a nearly edge-on 3D view spans many rows
/// along one axis only; a family still too dense after that is left out.
fn grid_lines(gb: &Bounds2, minor: f64, major: f64) -> Vec<([Vec2; 2], bool)> {
    let axis = |lo: f64, hi: f64| {
        let mut step = minor;
        for _ in 0..8 {
            let Some(((a, b), _)) = grid_index_ranges(&Bounds2::new(Vec2::new(lo, lo), Vec2::new(hi, hi)), step) else {
                step *= 5.0;
                continue;
            };
            return Some((a, b, step));
        }
        None
    };
    let is_major = |v: f64| ((v / major) - (v / major).round()).abs() < 1e-6;
    let mut lines = Vec::new();
    if let Some((x0, x1, step)) = axis(gb.min.x, gb.max.x) {
        for i in x0..=x1 {
            let x = i as f64 * step;
            lines.push(([Vec2::new(x, gb.min.y), Vec2::new(x, gb.max.y)], is_major(x)));
        }
    }
    if let Some((y0, y1, step)) = axis(gb.min.y, gb.max.y) {
        for j in y0..=y1 {
            let y = j as f64 * step;
            lines.push(([Vec2::new(gb.min.x, y), Vec2::new(gb.max.x, y)], is_major(y)));
        }
    }
    lines
}

pub(super) fn draw_grid(app: &CadApp, p: &egui::Painter, xf: &Xf) {
    let t = Tokens::get();
    let s = app.session.drafting_settings();
    let wb = xf.world_bounds();
    if s.gridmode && s.isodraft {
        draw_iso_grid(app, p, xf);
    } else if s.gridmode {
        let major_n = f64::from(s.gridmajor.max(1));
        let unit = if s.gridunit.x == 0.0 { s.snapunit.x } else { s.gridunit.x };
        let minor = adaptive(unit, xf.scale, 8.0);
        let major = minor * major_n;
        // Keep the visible grid's checked ranges in the snap frame, then map its lines through
        // the UCS and the view (including its twist); the painter clips them to the viewport.
        let space = app.session.space();
        let (origin, angle) = app.session.doc().map(|d| cadcraft_engine::snap::grid_frame_in(d, &space)).unwrap_or((Vec2::ZERO, 0.0));
        let gb = Bounds2::from_points(wb.corners().map(|p| (p - origin).rotate(-angle)));
        let world = |p: Vec2| origin + p.rotate(angle);
        let lines = grid_lines(&gb, minor, major).into_iter().map(|([a, b], is_major)| {
            Shape::line_segment([xf.to_screen(world(a)), xf.to_screen(world(b))], Stroke::new(1.0, if is_major { t.grid_major } else { t.grid_minor }))
        });
        p.extend(lines);
    }
    // The current UCS's X and Y axes through its origin.
    let u = app.session.input_ucs();
    let o = u.origin.xy();
    for (dir, color) in [(u.x.xy(), t.axis_x), (u.y.xy(), t.axis_y)] {
        if let Some(seg) = clip_infinite(xf, o, dir, false) {
            p.line_segment(seg, Stroke::new(1.0, color));
        }
    }
}

/// The isometric grid (SNAPSTYL 1): lines at 30°, 90° and 150° through the snap lattice, GRIDUNIT
/// Y apart along the axes, coarsened while they would crowd closer than 8 pixels.
fn draw_iso_grid(app: &CadApp, p: &egui::Painter, xf: &Xf) {
    use cadcraft_engine::snap::iso;
    let t = Tokens::get();
    let s = app.session.drafting_settings();
    let mut d = s.gridunit.y.max(1e-12);
    for _ in 0..40 {
        if d * 0.866 * xf.scale >= 8.0 {
            break;
        }
        d *= 5.0;
    }
    // In the current UCS (SNAPBASE from its origin, SNAPANG from its X axis).
    let space = app.session.space();
    let (origin, angle) = app.session.doc().map(|d| cadcraft_engine::snap::grid_frame_in(d, &space)).unwrap_or((Vec2::ZERO, 0.0));
    let lines = iso::grid_lines(xf.world_bounds(), d, origin, angle, s.gridmajor);
    p.extend(
        lines.into_iter().map(|l| {
            Shape::line_segment([xf.to_screen(l.a), xf.to_screen(l.b)], Stroke::new(1.0, if l.major { t.grid_major } else { t.grid_minor }))
        }),
    );
}

#[cfg(test)]
mod grid_range_tests {
    use cadcraft_geom::{Bounds2, Vec2};

    #[test]
    fn grid_index_ranges_survive_extreme_views() {
        let huge = Bounds2::new(Vec2::new(-1e300, -1e300), Vec2::new(1e300, 1e300));
        assert_eq!(super::grid_index_ranges(&huge, 1.0), None);
        let normal = Bounds2::new(Vec2::new(-5.0, 0.0), Vec2::new(5.0, 10.0));
        assert_eq!(super::grid_index_ranges(&normal, 1.0), Some(((-5, 5), (0, 10))));
    }

    /// A nearly edge-on view spans thousands of grid rows along one axis; the grid still shows
    /// lines, the dense family thinned rather than the whole grid dropped.
    #[test]
    fn a_nearly_edge_on_view_keeps_its_grid() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 1000.0));
        let cam = cadcraft_geom::Camera3D::from_view(cadcraft_geom::Vec3::new(0.0, -1.0, 0.02), 0.0);
        let xf = crate::canvas::Xf { rect, center: Vec2::ZERO, scale: 10.0, twist: 0.0, cam: Some(cam) };
        let wb = xf.world_bounds();
        assert_eq!(super::grid_index_ranges(&wb, 1.0), None, "the view is dense along y");
        let lines = super::grid_lines(&wb, 1.0, 10.0);
        assert!(lines.iter().any(|([a, b], _)| a.x == b.x), "no lines of constant x");
        assert!(lines.iter().any(|([a, b], _)| a.y == b.y), "no lines of constant y");
        assert!(lines.len() < 4000, "{} lines", lines.len());
    }
}
