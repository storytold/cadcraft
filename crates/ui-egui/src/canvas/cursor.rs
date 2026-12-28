use super::{CadApp, Color32, Pos2, Rect, Shape, SnapCycle, SnapHit, Stroke, Tokens, Vec2, Xf, pos2, snap, vec2};

/// The marker shape of a snap mode, centred on `at`.
fn draw_marker_shape(p: &egui::Painter, at: Pos2, hit: &SnapHit) {
    let t = Tokens::get();
    let s = crate::theme::snap_marker_half();
    let st = Stroke::new(2.0, t.snap);
    use snap::mode;
    match hit.mode {
        mode::END => {
            p.rect_stroke(Rect::from_center_size(at, vec2(2.0 * s, 2.0 * s)), 0.0, st, egui::StrokeKind::Middle);
        }
        mode::MID => {
            p.add(Shape::closed_line(vec![at + vec2(0.0, -s), at + vec2(s, s * 0.8), at + vec2(-s, s * 0.8)], st));
        }
        mode::CEN | mode::GCEN => {
            p.circle_stroke(at, s, st);
        }
        mode::QUA => {
            p.add(Shape::closed_line(vec![at + vec2(0.0, -s), at + vec2(s, 0.0), at + vec2(0.0, s), at + vec2(-s, 0.0)], st));
        }
        mode::INT | mode::APP => {
            p.line_segment([at + vec2(-s, -s), at + vec2(s, s)], st);
            p.line_segment([at + vec2(s, -s), at + vec2(-s, s)], st);
            if hit.mode == mode::APP {
                p.rect_stroke(Rect::from_center_size(at, vec2(2.0 * s, 2.0 * s)), 0.0, st, egui::StrokeKind::Middle);
            }
        }
        mode::PER => {
            p.line(vec![at + vec2(-s, -s), at + vec2(-s, s), at + vec2(s, s)], st);
            p.line(vec![at + vec2(-s, 0.0), at + vec2(0.0, 0.0), at + vec2(0.0, s)], st);
        }
        mode::TAN => {
            p.circle_stroke(at, s * 0.8, st);
            p.line_segment([at + vec2(-s, -s), at + vec2(s, -s)], st);
        }
        mode::NOD => {
            p.circle_stroke(at, s, st);
            p.line_segment([at + vec2(-s, -s), at + vec2(s, s)], st);
            p.line_segment([at + vec2(s, -s), at + vec2(-s, s)], st);
        }
        mode::INS => {
            p.line(
                vec![
                    at + vec2(-s, -s),
                    at + vec2(0.0, -s),
                    at + vec2(0.0, 0.0),
                    at + vec2(s, 0.0),
                    at + vec2(s, s),
                    at + vec2(-s, s),
                    at + vec2(-s, -s),
                ],
                st,
            );
        }
        _ => {
            p.line(vec![at + vec2(-s, -s), at + vec2(s, -s), at + vec2(-s, s), at + vec2(s, s), at + vec2(-s, -s)], st);
        }
    }
}

/// The AutoSnap marker at the snap point and the tooltip naming the snap, each as AUTOSNAP
/// allows (`marker`: bit 1, `tooltip`: bit 2).
pub(super) fn draw_snap_marker(p: &egui::Painter, at: Pos2, hit: &SnapHit, marker: bool, tooltip: bool) {
    if marker {
        draw_marker_shape(p, at, hit);
    }
    if tooltip {
        let galley = p.layout_no_wrap(crate::i18n::t(hit.name).to_string(), crate::theme::small(), Color32::BLACK);
        let r = Rect::from_min_size(at + vec2(10.0, 10.0), galley.size() + vec2(6.0, 2.0));
        p.rect_filled(r, 2.0, Color32::from_rgb(0xff, 0xff, 0xe1));
        p.galley(r.min + vec2(3.0, 1.0), galley, Color32::BLACK);
    }
}

/// The whole degrees (0–359) a tracking tooltip shows for the path `from` → `to`, measured from
/// the current UCS's X axis at `ucs` radians.
pub(super) fn tooltip_angle(from: Vec2, to: Vec2, ucs: f64) -> i64 {
    ((from.angle_to(to) - ucs).to_degrees().round() as i64).rem_euclid(360)
}

/// Acquired tracking points (small `+`, `//` for a Parallel line), the dotted paths the cursor
/// is on and the tooltip naming them ("Endpoint: 5.0000 < 90°").
/// `ucs`: the current UCS's X axis (radians), which the tooltips measure angles from; `tooltips`:
/// AUTOSNAP bit 32, the AutoTrack tooltips.
pub(super) fn draw_tracking(
    p: &egui::Painter,
    xf: &Xf,
    acquired: &[snap::tracking::Acquired],
    track: Option<&snap::tracking::Track>,
    far: f64,
    ucs: f64,
    tooltips: bool,
) {
    use snap::tracking::{Acquired, PathShape};
    let t = Tokens::get();
    let st = Stroke::new(1.0, t.snap);
    for a in acquired {
        let c = xf.to_screen(a.at());
        if let Acquired::Parallel { .. } = a {
            p.line_segment([c + vec2(-5.0, 3.0), c + vec2(-1.0, -5.0)], st);
            p.line_segment([c + vec2(1.0, 3.0), c + vec2(5.0, -5.0)], st);
        } else {
            p.line_segment([c + vec2(-4.0, 0.0), c + vec2(4.0, 0.0)], st);
            p.line_segment([c + vec2(0.0, -4.0), c + vec2(0.0, 4.0)], st);
        }
    }
    let Some(tr) = track else { return };
    let mut tips = Vec::new();
    for path in &tr.paths {
        // Around the cursor only (a path's origin may be far off screen).
        let pts: Vec<Pos2> = match path.shape {
            PathShape::Ray { origin, dir } => {
                let back = (tr.point - origin).dot(dir).clamp(0.0, far);
                vec![xf.to_screen(tr.point - dir * back), xf.to_screen(tr.point + dir * far)]
            }
            PathShape::Line { dir, .. } => vec![xf.to_screen(tr.point - dir * far), xf.to_screen(tr.point + dir * far)],
            PathShape::Circle { center, radius, .. } => {
                let (a0, span) = (center.angle_to(tr.point), (far / radius).min(std::f64::consts::PI));
                (0..=96).map(|i| xf.to_screen(Vec2::polar(center, radius, a0 - span + span * f64::from(i) / 48.0))).collect()
            }
            PathShape::Ellipse { center, major, ratio, .. } => {
                let e = cadcraft_geom::Ellipse::full(center, major, ratio);
                let (t0, span) = (e.param_of(tr.point), (far / (major.len() * ratio.min(1.0))).min(std::f64::consts::PI));
                (0..=96).map(|i| xf.to_screen(e.at_param(t0 - span + span * f64::from(i) / 48.0))).collect()
            }
        };
        p.extend(Shape::dotted_line(&pts, t.snap, 6.0, 1.0));
        let (distance, angle) = (cadcraft_engine::units::format_distance(path.from.dist(tr.point), 2, 4), tooltip_angle(path.from, tr.point, ucs));
        tips.push(if path.name == "Polar" {
            crate::tf!("Polar: {distance} < {angle}°", distance = distance, angle = angle)
        } else {
            crate::tf!("{name}: {distance} < {angle}°", name = crate::i18n::t(path.name), distance = distance, angle = angle)
        });
    }
    if let Some(o) = tr.object {
        tips.push(crate::i18n::t(o).to_string());
    }
    let at = xf.to_screen(tr.point);
    if tr.paths.len() > 1 || tr.object.is_some() {
        p.line_segment([at + vec2(-4.0, -4.0), at + vec2(4.0, 4.0)], st);
        p.line_segment([at + vec2(4.0, -4.0), at + vec2(-4.0, 4.0)], st);
    }
    // AUTOSNAP bit 32: the AutoTrack tooltip.
    if tooltips {
        tooltip(p, at + vec2(16.0, 18.0), &tips.join(", "));
    }
}

/// The rubber-band and snap-adjusted cursor point for the current prompt (the engine's
/// `Session::snap_cursor`: object snaps, acquiring tracking points, grid, tracking paths, ortho).
/// `shift` is the Shift of the press this point is for (the live modifier when hovering): it
/// overrides ortho, so a Shift click keeps it even when Shift was let go before the button.
pub(super) fn effective_point(app: &mut CadApp, raw: Vec2, xf: &Xf, ctx: &egui::Context, shift: bool) -> Vec2 {
    let prompt = app.session.current_prompt();
    let wants_point = prompt.as_ref().is_some_and(cadcraft_engine::pointmod::accepts);
    let base = prompt.as_ref().and_then(|p| p.base);
    let deferred = prompt.as_ref().is_some_and(|p| p.deferred);
    let corner = prompt.as_ref().is_some_and(|p| p.corner);
    app.canvas.snap = None;
    app.canvas.track = None;
    app.canvas.grid = None;
    if !wants_point || app.session.pending_window.is_some() {
        if !wants_point {
            app.session.tracking.clear();
        }
        return raw;
    }
    let now = ctx.input(|i| i.time);
    let q =
        snap::tracking::CursorQuery { base, deferred, corner, aperture: app.session.settings.aperture / xf.scale, tol: 6.0 / xf.scale, now, shift };
    let r = app.session.snap_cursor(raw, &q);
    if r.wait {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(snap::tracking::DWELL / 4.0));
    }
    app.canvas.snap = r.snap;
    app.canvas.track = r.track;
    app.canvas.grid = r.grid;
    r.point
}

/// Where the crosshair is drawn for the pointer at `hover`: on the object snap point while the
/// AutoSnap magnet (AUTOSNAP bit 4) holds the cursor there, or on the grid point snap mode holds the
/// cursor on at a point prompt, so it steps from grid point to grid point; at the pointer otherwise.
/// With the magnet off the crosshair goes where it would without an object snap (the grid point
/// with snap mode on, else the pointer), and only the marker shows where the pick will land.
pub(super) fn crosshair_at(app: &CadApp, xf: &Xf, hover: Pos2) -> Pos2 {
    let magnet = app.session.settings.autosnap_magnet && app.canvas.snap.is_some();
    let held = if magnet { app.canvas.cursor } else { app.canvas.grid };
    held.map(|g| xf.to_screen(g)).filter(|p| p.is_finite()).unwrap_or(hover)
}

/// Where the crosshair is drawn ([`crosshair_at`]) and its ink, taken from the surface under
/// that centre: the painted sheet `paper` or the `surround`, or the theme's crosshair colour
/// with no sheet.
pub(super) fn crosshair_spot(app: &CadApp, xf: &Xf, hover: Pos2, paper: Option<Rect>, t: &Tokens, surround: Color32) -> (Pos2, Color32) {
    let at = crosshair_at(app, xf, hover);
    let ink = paper.map_or(t.crosshair, |paper| crate::theme::crosshair_color(if paper.contains(at) { t.paper } else { surround }));
    (at, ink)
}

fn tooltip(p: &egui::Painter, at: Pos2, text: &str) {
    let galley = p.layout_no_wrap(text.to_string(), crate::theme::small(), Color32::from_rgb(0x20, 0x20, 0x20));
    let r = Rect::from_min_size(at, galley.size() + vec2(8.0, 4.0));
    p.rect_filled(r, 2.0, Color32::from_rgb(0xf4, 0xf4, 0xf4));
    p.galley(r.min + vec2(4.0, 2.0), galley, Color32::BLACK);
}

/// Half the side of the pick box: the pick aperture (PICKBOX × 1.5 pixels, as `select::pick` is
/// called with), so the square shows what a click hits. `None` when PICKBOX is 0 (no box).
/// The candidate Tab has cycled to, if cycling: a Tab press starts or advances it, and the
/// cursor leaving the aperture where it started ends it.
fn snap_cycle(app: &mut CadApp, raw: Vec2, ap: f64) -> Option<usize> {
    let tab = std::mem::take(&mut app.canvas.snap_tab);
    let c = &mut app.canvas.snap_cycle;
    if c.is_some_and(|c| c.anchor.dist(raw) > ap) {
        *c = None;
    }
    if tab {
        *c = Some(c.map_or(SnapCycle { anchor: raw, index: 1 }, |c| SnapCycle { index: c.index + 1, ..c }));
    }
    c.map(|c| c.index)
}

/// The cursor under a one-pick object snap override (`Session::snap_override`: END, NON…) or
/// while Tab cycles the candidates: the snap of that mode (or the cycled candidate) replaces
/// what the running snaps found; with none, a running snap no longer holds the cursor.
pub(super) fn override_cursor(app: &mut CadApp, raw: Vec2, xf: &Xf) {
    let over = app.session.snap_override();
    let ap = app.session.settings.aperture / xf.scale;
    let cycle = snap_cycle(app, raw, ap);
    let prompt = app.session.current_prompt();
    let wants_point = prompt.as_ref().is_some_and(cadcraft_engine::pointmod::accepts);
    if (over.is_none() && cycle.is_none()) || !wants_point || app.session.pending_window.is_some() {
        return;
    }
    let base = prompt.as_ref().and_then(|p| p.base);
    let deferred = prompt.as_ref().is_some_and(|p| p.deferred);
    let s = &app.session.settings;
    let osmode = over.unwrap_or(s.osmode) | if s.osnaphatch { snap::mode::HATCH } else { 0 };
    let Ok(st) = app.session.state() else { return };
    let space = st.edit_space();
    let frozen = st.viewport_frozen();
    let hit = match cycle {
        Some(i) => {
            let cands = cadcraft_engine::pointmod::snap_candidates_with_frozen(&st.doc, &space, raw, ap, osmode, base, deferred, frozen);
            cands.get(i % cands.len().max(1)).copied()
        }
        None => snap::osnap_with_frozen(&st.doc, &space, raw, ap, osmode, base, deferred, frozen),
    };
    let p = match (hit, app.canvas.snap) {
        (Some(h), _) => {
            app.canvas.snap = Some(h);
            h.point
        }
        (None, Some(_)) => {
            app.canvas.snap = None;
            raw
        }
        (None, None) => return,
    };
    app.canvas.cursor = Some(p);
    app.session.cursor = p;
    app.session.cursor_deferred = app.canvas.snap.and_then(|h| h.deferred);
}

/// The aperture box (APBOX) shows while a point prompt runs object snaps: a square of APERTURE
/// pixels around the pointer, the reach of the snap search, which is measured from the pointer
/// even while the magnet holds the crosshair on a snap point. A one-off override
/// (`END`, `NON`) decides for its pick, as it does in [`override_cursor`]: `END` shows the box
/// while F3 has the running snaps off, `NON` hides it while they are on.
pub(super) fn aperture_box_shown(app: &CadApp) -> bool {
    let s = &app.session.settings;
    let mode = app.session.snap_override().unwrap_or(s.osmode);
    s.apbox
        && mode != 0
        && mode & snap::mode::OFF == 0
        && app.session.pending_window.is_none()
        && app.session.current_prompt().is_some_and(|p| cadcraft_engine::pointmod::accepts(&p))
}

/// The aperture box around `at` (the pointer), in the crosshair's colour.
pub(super) fn draw_aperture_box(p: &egui::Painter, at: Pos2, aperture: f64, ink: Color32) {
    let half = aperture as f32;
    if half.is_finite() && half >= 1.0 {
        p.rect_stroke(Rect::from_center_size(at, vec2(2.0 * half, 2.0 * half)), 0.0, Stroke::new(1.0, ink), egui::StrokeKind::Middle);
    }
}

/// Half the side of the pick box (`PICKBOX * 1.5` screen points), or `None` when `PICKBOX` is 0.
fn pickbox_half(pickbox: f64) -> Option<f32> {
    let half = (pickbox * 1.5) as f32;
    (half.is_finite() && half >= 1.0).then_some(half)
}

/// How far the crosshair's arms reach from the cursor in the drawing area `rect`: along the
/// horizontal, along the vertical and along an isometric axis. CURSORSIZE is a percentage of the
/// area's height; at 100 the arms run out to the edges of the area wherever the cursor is (the
/// horizontal one is as long as the width, which a window wider than it is tall needs).
fn crosshair_reach(rect: Rect, percent: f64) -> (f32, f32, f32) {
    let len = (rect.height() * percent as f32 / 100.0).max(12.0);
    if percent >= 100.0 {
        let diagonal = rect.size().length();
        return (rect.width().max(len), rect.height().max(len), diagonal.max(len));
    }
    (len, len, len)
}

/// Draws the canvas cursor at `at`: the full crosshair with pickbox when idle, crosshair lines
/// only at point prompts, and the pickbox square alone at command object-selection prompts.
pub(super) fn draw_crosshair(app: &CadApp, p: &egui::Painter, rect: Rect, at: Pos2, pickbox: bool, ink: Color32) {
    let st = Stroke::new(1.0, ink);
    let (len_x, len_y, len_iso) = crosshair_reach(rect, app.session.settings.cursorsize);
    let picking_in_cmd = pickbox && app.session.current_prompt().is_some_and(|pr| pr.picks_objects());
    let pb = if pickbox { pickbox_half(app.session.settings.pickbox).or(picking_in_cmd.then_some(1.5)) } else { None };
    let gap = pb.unwrap_or(0.0);
    // At a command prompt that selects objects, AutoCAD shows only the pickbox square (no
    // crosshair lines); when idle or once a selection window corner is picked, the crosshair
    // lines are drawn.
    if !picking_in_cmd {
        // Along the isometric plane's axes in isometric drafting.
        if app.session.settings.isodraft {
            for a in cadcraft_engine::snap::iso::cursor_axes(&app.session.settings) {
                let dir = vec2(a.cos() as f32, -(a.sin() as f32));
                p.line_segment([at - dir * len_iso, at - dir * gap], st);
                p.line_segment([at + dir * gap, at + dir * len_iso], st);
            }
        } else {
            p.line_segment([pos2(at.x - len_x, at.y), pos2(at.x - gap, at.y)], st);
            p.line_segment([pos2(at.x + gap, at.y), pos2(at.x + len_x, at.y)], st);
            p.line_segment([pos2(at.x, at.y - len_y), pos2(at.x, at.y - gap)], st);
            p.line_segment([pos2(at.x, at.y + gap), pos2(at.x, at.y + len_y)], st);
        }
    }
    if let Some(pb) = pb {
        p.rect_stroke(Rect::from_center_size(at, vec2(pb * 2.0, pb * 2.0)), 0.0, st, egui::StrokeKind::Middle);
    }
}
