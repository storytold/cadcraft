//! Object details on hover: after the cursor rests briefly on an object that a click would pick,
//! a small card beside it shows what matters for that kind of object (a line's length and angle,
//! a circle's radius and area, a polyline's total and the segment under the cursor, …) and its
//! layer. Options ▸ Selection turns it off (`hoverDetails`).

use super::{CadApp, Handle, Pos2, Rect, Stroke, Tokens, vec2};
use cadcraft_doc::{DimKind, EntityKind};
use cadcraft_geom::Vec2;

/// How long the cursor rests on an object before its card shows, in seconds.
const DELAY: f64 = 0.4;
/// How far (screen points) the cursor may drift and still count as resting.
const REST_SLOP: f32 = 3.0;
/// The most a hatch's area may take to work out (its loops × their vertices, about 4,000 square
/// islands) before its card leaves the area out: the card is worked out in a frame of the canvas.
const MAX_HATCH_WORK: usize = 100_000_000;

/// The details card for one hovered object.
#[derive(Clone, Debug, PartialEq)]
pub struct HoverTip {
    /// The drawing (`DocState::uid`) and its revision the rows were worked out from: handles
    /// repeat across drawings, and an edit (Properties, undo, a units change) changes the rows.
    doc: (u64, u64),
    handle: Handle,
    /// The polyline segment under the cursor, when that changes what the card says.
    segment: Option<usize>,
    /// Where the cursor came to rest (screen) and when (egui time, seconds): moving it starts the
    /// wait again, so the card shows only once the cursor rests.
    rest_at: Pos2,
    since: f64,
    /// The title and rows are worked out: that waits until the cursor has rested for [`DELAY`], so
    /// that passing over an object (a hatch's area is costly) measures nothing.
    pub(super) described: bool,
    pub title: String,
    pub rows: Vec<(String, String)>,
}

/// How the drawing writes lengths, areas and angles.
struct Fmt {
    lu: i64,
    lp: i64,
    au: i64,
    ap: i64,
    angles: cadcraft_engine::units::AngleSettings,
}

impl Fmt {
    fn of(app: &CadApp) -> Self {
        let (lu, lp) = super::length_units(&app.session);
        let (au, ap) = app.session.doc().map(|d| (d.header.i64("AUNITS", 0), d.header.i64("AUPREC", 0))).unwrap_or((0, 0));
        Fmt { lu, lp, au, ap, angles: app.session.angle_settings() }
    }
    /// A plain number (a scale factor), not a distance in the drawing's units.
    fn num(&self, v: f64) -> String {
        cadcraft_engine::units::fixed(v, self.lp.clamp(0, 8) as usize)
    }
    fn len(&self, v: f64) -> String {
        cadcraft_engine::units::format_distance(v, self.lu, self.lp)
    }
    fn area(&self, v: f64) -> String {
        cadcraft_engine::units::fixed(v.abs(), self.lp.clamp(0, 8) as usize)
    }
    /// A size of angle (a sweep), not a direction.
    fn sweep(&self, a: f64) -> String {
        cadcraft_engine::units::format_angle(a, self.au, self.ap)
    }
    /// A direction (radians counterclockwise from +X), as the drawing measures directions.
    fn dir(&self, a: f64) -> String {
        cadcraft_engine::units::format_angle(self.angles.shown(a), self.au, self.ap)
    }
}

fn row(label: &str, value: String) -> (String, String) {
    (label.to_string(), value)
}

/// Shorten `s` to one line of at most `n` characters.
fn short(s: &str, n: usize) -> String {
    let line = s.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    let more = line.chars().count() > n || s.trim().lines().count() > 1;
    let cut: String = line.chars().take(n).collect();
    if more { format!("{cut}…") } else { cut }
}

/// The polyline segment nearest `at` (world), with its length, numbered as
/// [`cadcraft_geom::Polyline::segments`] numbers them; `None` with fewer than two segments.
/// Walks the vertices in place, so following the cursor along a large polyline allocates nothing.
fn segment_at(vertices: &[cadcraft_geom::PolyVertex], closed: bool, at: Vec2) -> Option<(usize, f64)> {
    let n = vertices.len();
    let count = if closed { n } else { n.saturating_sub(1) };
    let mut nearest: Option<(usize, f64, f64)> = None;
    let mut index = 0;
    for i in 0..count {
        let (Some(v), Some(w)) = (vertices.get(i), vertices.get((i + 1) % n.max(1))) else { continue };
        if v.p.near(w.p, cadcraft_geom::EPS) && v.bulge.abs() < 1e-12 {
            continue;
        }
        let seg = match cadcraft_geom::bulge_to_arc(v.p, w.p, v.bulge) {
            Some((arc, ccw)) => cadcraft_geom::Segment::Arc { arc, ccw },
            None => cadcraft_geom::Segment::Line(cadcraft_geom::Line::new(v.p, w.p)),
        };
        let d = seg.closest(at).dist(at);
        if nearest.is_none_or(|(_, best, _)| d < best) {
            nearest = Some((index, d, seg.len()));
        }
        index += 1;
    }
    nearest.filter(|_| index >= 2).map(|(i, _, l)| (i, l))
}

/// The segment under `at` (world) when `h` is a polyline: `Some(segment)` for a polyline,
/// `None` for anything else.
fn polyline_segment(app: &CadApp, h: Handle, at: Option<Vec2>) -> Option<Option<usize>> {
    let doc = app.session.doc().ok()?;
    match &doc.entity(h)?.kind {
        EntityKind::LwPolyline(p) => Some(at.and_then(|at| segment_at(&p.vertices, p.closed, at)).map(|(i, _)| i)),
        _ => None,
    }
}

/// The length along `points` in 3D, back to the first when `closed`.
pub(crate) fn path_len(points: &[cadcraft_geom::Vec3], closed: bool) -> f64 {
    let open: f64 = points.windows(2).map(|w| (w[1] - w[0]).len()).sum();
    match (closed, points.first(), points.last()) {
        (true, Some(a), Some(b)) => open + (*a - *b).len(),
        _ => open,
    }
}

/// For a continuous, clamped polynomial spline the chord and control polygon
/// bound its length from below and above. Keep an estimate only where those
/// bounds agree. Even sampling every knot can miss a bend between knots.
fn straight_spline_length(s: &cadcraft_geom::Spline) -> Option<f64> {
    let active = s.knots.get(s.degree..=s.control.len())?;
    if s.closed || !s.weights.is_empty() || active.first() != s.knots.first() || active.last() != s.knots.last() {
        return None;
    }
    // Restrict the fallback to simple interior knots, so there are no jumps.
    if !active.is_sorted_by(|a, b| a < b) {
        return None;
    }
    let chord = s.control.first()?.dist(*s.control.last()?);
    let polygon: f64 = s.control.windows(2).map(|w| w[0].dist(w[1])).sum();
    (chord > 0.0 && chord.is_finite() && chord == polygon).then_some(chord)
}

/// The card's title and rows for object `h`, with the polyline segment under `at` (world).
pub(super) fn describe(app: &CadApp, h: Handle, at: Option<Vec2>) -> Option<(String, Vec<(String, String)>, Option<usize>)> {
    let doc = app.session.doc().ok()?;
    let e = doc.entity(h)?;
    let f = Fmt::of(app);
    let curve_len = || cadcraft_engine::cmd::curves::Chain::of(&e.kind).map(|c| c.len()).filter(|l| l.is_finite());
    let mut rows = Vec::new();
    let mut segment = None;
    match &e.kind {
        EntityKind::Line(l) => {
            let d = l.b - l.a;
            rows.push(row(crate::tl!("Length"), f.len(d.len())));
            // A line straight up the Z axis has no direction in plan: leave the angle out rather
            // than show 0.
            if d.xy().len() > cadcraft_geom::EPS {
                rows.push(row(crate::tl!("Angle"), f.dir(d.xy().angle())));
            }
            rows.push(row(crate::tl!("Delta X"), f.len(d.x)));
            rows.push(row(crate::tl!("Delta Y"), f.len(d.y)));
            if d.z != 0.0 {
                rows.push(row(crate::tl!("Delta Z"), f.len(d.z)));
            }
        }
        EntityKind::Arc(a) => {
            let g = cadcraft_geom::Arc::new(a.center.xy(), a.radius, a.start, a.end);
            rows.push(row(crate::tl!("Radius"), f.len(a.radius)));
            rows.push(row(crate::tl!("Arc length"), f.len(g.len())));
            rows.push(row(crate::tl!("Included angle"), f.sweep(g.sweep())));
        }
        EntityKind::Circle(c) => {
            rows.push(row(crate::tl!("Radius"), f.len(c.radius)));
            rows.push(row(crate::tl!("Diameter"), f.len(c.radius * 2.0)));
            rows.push(row(crate::tl!("Circumference"), f.len(std::f64::consts::TAU * c.radius)));
            rows.push(row(crate::tl!("Area"), f.area(std::f64::consts::PI * c.radius * c.radius)));
        }
        EntityKind::Ellipse(el) => {
            let major = el.major.xy().len();
            rows.push(row(crate::tl!("Major radius"), f.len(major)));
            rows.push(row(crate::tl!("Minor radius"), f.len(major * el.ratio)));
            if let Some(l) = curve_len() {
                rows.push(row(crate::tl!("Length"), f.len(l)));
            }
        }
        EntityKind::LwPolyline(p) => {
            let g = cadcraft_geom::Polyline { vertices: p.vertices.clone(), closed: p.closed };
            rows.push(row(crate::tl!("Length"), f.len(g.len())));
            if p.closed {
                rows.push(row(crate::tl!("Area"), f.area(g.area())));
            }
            if let Some((i, l)) = at.and_then(|at| segment_at(&p.vertices, p.closed, at)) {
                rows.push((crate::tf!("Segment {n}", n = i + 1), f.len(l)));
                segment = Some(i);
            }
        }
        EntityKind::Spline(s) => {
            use cadcraft_engine::properties::{SplineLengthError, spline_length};
            let shown = match spline_length(&[s]) {
                Ok(length) => Some(f.len(length)),
                Err(SplineLengthError::TooComplex | SplineLengthError::ShortSpan) => {
                    straight_spline_length(s).map(|l| crate::tf!("Approx. {length}", length = f.len(l)))
                }
                Err(_) => None,
            };
            rows.push(row(crate::tl!("Length"), shown.unwrap_or_else(|| crate::tl!("Not available").to_string())));
        }
        // These two leave the XY plane, and `Chain` measures in plan: measure along them in 3D.
        EntityKind::Polyline3d(p) => rows.push(row(crate::tl!("Length"), f.len(path_len(&p.points, p.closed)))),
        EntityKind::Helix(hx) => {
            // Its fit points are a few per turn, too coarse for a length: sample it finely.
            let n = (hx.turns.abs() * 360.0).ceil().clamp(64.0, 200_000.0) as usize;
            let points: Vec<_> = (0..=n).map(|i| hx.point_at(i as f64 / n as f64)).collect();
            rows.push(row(crate::tl!("Length"), f.len(path_len(&points, false))));
            if hx.top_radius == hx.base_radius {
                rows.push(row(crate::tl!("Radius"), f.len(hx.base_radius)));
            } else {
                rows.push(row(crate::tl!("Base radius"), f.len(hx.base_radius)));
                rows.push(row(crate::tl!("Top radius"), f.len(hx.top_radius)));
            }
            rows.push(row(crate::tl!("Height"), f.len(hx.height)));
            rows.push(row(crate::tl!("Turns"), f.num(hx.turns)));
        }
        EntityKind::Point(pt) => {
            rows.push(row(crate::tl!("X"), f.len(pt.p.x)));
            rows.push(row(crate::tl!("Y"), f.len(pt.p.y)));
        }
        EntityKind::Text(t) => {
            rows.push(row(crate::tl!("Contents"), short(&t.value, 32)));
            rows.push(row(crate::tl!("Height"), f.len(t.height)));
        }
        EntityKind::MText(t) => {
            rows.push(row(crate::tl!("Contents"), short(&cadcraft_fonts::plain_mtext(&t.contents), 32)));
            rows.push(row(crate::tl!("Text height"), f.len(t.height)));
        }
        EntityKind::Insert(i) => {
            rows.push(row(crate::tl!("Name"), i.block.clone()));
            rows.push(row(crate::tl!("Rotation"), f.dir(i.rotation)));
            let s = if i.scale.x == i.scale.y { f.num(i.scale.x) } else { format!("{} × {}", f.num(i.scale.x), f.num(i.scale.y)) };
            rows.push(row(crate::tl!("Scale"), s));
        }
        EntityKind::Dimension(dm) => {
            let m = cadcraft_render::dimension_in(doc, dm).measurement;
            let angular = matches!(dm.kind, DimKind::Angular | DimKind::Angular3P);
            if m.is_finite() {
                rows.push(row(crate::tl!("Measurement"), if angular { f.sweep(m) } else { f.len(m) }));
            }
        }
        EntityKind::Hatch(hx) => {
            rows.push(row(crate::tl!("Pattern"), if hx.solid { crate::tl!("Solid").to_string() } else { hx.pattern.clone() }));
            // As AREA measures it: what the hatch fills under its island style, and no row where
            // AREA refuses (an area or perimeter past f64's range).
            if let Some((area, perimeter)) = cadcraft_engine::cmd::hatch_area(hx, MAX_HATCH_WORK)
                && area.is_finite()
                && perimeter.is_finite()
                && area > 0.0
            {
                rows.push(row(crate::tl!("Area"), f.area(area)));
            }
        }
        _ => {
            if let Some(l) = curve_len() {
                rows.push(row(crate::tl!("Length"), f.len(l)));
            }
        }
    }
    rows.push(row(crate::tl!("Layer"), e.common.layer.clone()));
    Some((crate::i18n::t(e.kind.type_name()).to_string(), rows, segment))
}

/// Keep the card in step with the hovered object; work it out (only once the cursor has rested for
/// [`DELAY`]) and again only when the object, its drawing's revision or (for a polyline) the segment
/// under the cursor changes. `screen` is the cursor on screen, `at` the same point in the drawing.
pub(super) fn update(app: &mut CadApp, now: f64, screen: Pos2, at: Option<Vec2>) {
    // Only between commands: while a command asks for objects, the card would cover what is picked.
    // And only where the hover highlight shows (SELECTIONPREVIEW): selection cycling can set
    // the hovered object even with the preview off.
    let idle = app.session.running.is_none() && app.session.previews_selection();
    let hover = app.canvas.hover.filter(|_| app.options.hover_details && idle && app.canvas.cycle.is_none());
    let (Some(h), Ok(st)) = (hover, app.session.state()) else {
        clear(app);
        return;
    };
    let doc = (st.uid, st.revision);
    let old = app.canvas.hover_details.as_ref().filter(|t| t.doc.0 == doc.0 && t.handle == h);
    // The wait starts again whenever the cursor moves, even along the same object.
    let (rest_at, since) = match old {
        Some(t) if t.rest_at.distance(screen) <= REST_SLOP => (t.rest_at, t.since),
        _ => (screen, now),
    };
    // A card only changes with its drawing's revision, except a polyline's, which follows the
    // segment under the cursor: that is looked up in place, and the card worked out again only
    // when it changes.
    let fresh = old.is_some_and(|t| t.described && t.doc == doc && (t.segment.is_none() || polyline_segment(app, h, at) == Some(t.segment)));
    if fresh {
        if let Some(t) = app.canvas.hover_details.as_mut() {
            (t.rest_at, t.since) = (rest_at, since);
        }
        return;
    }
    // Until the cursor has rested the card is not shown, so nothing is measured for it: a card
    // without rows holds the place, and `draw` asks for a frame when the wait is over.
    app.canvas.hover_details = if since + DELAY - now > 0.0 {
        Some(HoverTip { doc, handle: h, segment: None, rest_at, since, described: false, title: String::new(), rows: Vec::new() })
    } else {
        describe(app, h, at).map(|(title, rows, segment)| HoverTip { doc, handle: h, segment, rest_at, since, described: true, title, rows })
    };
}

/// Drop the card (the cursor left the drawing area, or nothing is under it).
pub(super) fn clear(app: &mut CadApp) {
    app.canvas.hover_details = None;
}

/// `r` moved the least distance that puts it inside `clip`; a card larger than `clip` keeps its
/// top-left corner inside.
fn keep_inside(r: Rect, clip: Rect) -> Rect {
    let shift = |lo: f32, hi: f32, min: f32, max: f32| {
        if lo < min || hi - lo > max - min {
            min - lo
        } else if hi > max {
            max - hi
        } else {
            0.0
        }
    };
    r.translate(vec2(shift(r.left(), r.right(), clip.left(), clip.right()), shift(r.top(), r.bottom(), clip.top(), clip.bottom())))
}

/// Paint the card below and right of the cursor at `at`, once it has rested for [`DELAY`].
pub(super) fn draw(app: &CadApp, ui: &egui::Ui, p: &egui::Painter, at: Pos2, now: f64) {
    let Some(tip) = &app.canvas.hover_details else { return };
    let wait = tip.since + DELAY - now;
    if wait > 0.0 {
        p.ctx().request_repaint_after(std::time::Duration::from_secs_f64(wait));
        return;
    }
    if !tip.described {
        return;
    }
    let t = Tokens::get();
    let font = crate::theme::small();
    let title = p.layout_no_wrap(tip.title.clone(), font.clone(), t.text);
    let rows: Vec<_> = tip
        .rows
        .iter()
        .map(|(l, v)| (p.layout_no_wrap(l.clone(), font.clone(), t.text_dim), p.layout_no_wrap(v.clone(), font.clone(), t.text)))
        .collect();
    let (pad, gap, line) = (6.0, 12.0, title.size().y + 2.0);
    let label_w = rows.iter().map(|(l, _)| l.size().x).fold(0.0, f32::max);
    let value_w = rows.iter().map(|(_, v)| v.size().x).fold(0.0, f32::max);
    let w = (label_w + gap + value_w).max(title.size().x) + 2.0 * pad;
    let h = line * (1 + rows.len()) as f32 + 4.0 + 2.0 * pad - 2.0;
    let mut r = Rect::from_min_size(at + vec2(18.0, 18.0), vec2(w, h));
    // Keep it on screen: flip to the other side of the cursor near the right or bottom edge.
    let clip = p.clip_rect();
    if r.right() > clip.right() {
        r = r.translate(vec2(-(w + 36.0), 0.0));
    }
    if r.bottom() > clip.bottom() {
        r = r.translate(vec2(0.0, -(h + 36.0)));
    }
    // A flip can push it past the other edge of a small drawing area: slide it back inside.
    let r = keep_inside(r, clip);
    p.rect_filled(r, 3.0, t.cmd_bg);
    p.rect_stroke(r, 3.0, Stroke::new(1.0, t.cmd_border), egui::StrokeKind::Inside);
    let mut y = r.min.y + pad;
    p.galley(Pos2::new(r.min.x + pad, y), title, t.text);
    y += line + 2.0;
    p.line_segment([Pos2::new(r.min.x + pad, y - 2.0), Pos2::new(r.max.x - pad, y - 2.0)], Stroke::new(1.0, t.cmd_border));
    y += 2.0;
    for (l, v) in rows {
        p.galley(Pos2::new(r.min.x + pad, y), l, t.text_dim);
        p.galley(Pos2::new(r.min.x + pad + label_w + gap, y), v, t.text);
        y += line;
    }
    // Painted, so give assistive technology the same text as a tooltip node, announced politely
    // when it appears.
    let text = std::iter::once(tip.title.clone()).chain(tip.rows.iter().map(|(l, v)| format!("{l}: {v}"))).collect::<Vec<_>>().join(", ");
    ui.ctx().accesskit_node_builder(egui::Id::unique("cadcraft-hover-details"), |node| {
        node.set_role(egui::accesskit::Role::Tooltip);
        node.set_label(text);
        node.set_live(egui::accesskit::Live::Polite);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_engine::Session;
    use serde_json::json;

    /// The card for the last object drawn in `session`, with the cursor at `at` (world).
    fn card(session: Session, at: Option<Vec2>) -> (String, Vec<(String, String)>) {
        let app = CadApp::new(session, crate::Services::default());
        let h = *app.session.doc().unwrap().model.handles().last().unwrap();
        let (title, rows, _) = describe(&app, h, at).unwrap();
        (title, rows)
    }

    fn number(rows: &[(String, String)], label: &str) -> f64 {
        let v = rows.iter().find(|(l, _)| l == label).map(|(_, v)| v.as_str()).unwrap_or_else(|| panic!("no {label} in {rows:?}"));
        v.trim().parse().unwrap_or_else(|_| panic!("{label} is not a number: {v}"))
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-3
    }

    /// A rational quarter circle has length 5π. At eight places the chords
    /// used to draw it fall short of that length (#3976).
    #[test]
    fn spline_length_on_hover_is_the_arc_length() {
        let mut s = Session::new();
        s.execute("setvar", &json!({ "name": "LUPREC", "value": 8 })).unwrap();
        let arc =
            cadcraft_geom::Spline::from_conic_arc(Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), 0.0, std::f64::consts::FRAC_PI_2).unwrap();
        s.add_entity(EntityKind::Spline(arc)).unwrap();
        let (_, rows) = card(s, None);
        assert!((number(&rows, "Length") - 5.0 * std::f64::consts::PI).abs() <= 5e-9, "{rows:?}");
    }

    /// Keep a labelled estimate for straight splines outside the interactive
    /// budget or with knot spans too short for the arc-length integrator.
    #[test]
    fn spline_length_on_hover_marks_approximations() {
        use cadcraft_geom::Spline;
        let mut tiny = Spline::from_line(Vec2::ZERO, Vec2::new(3.0, 4.0), 1);
        tiny.knots = vec![0.0, 0.0, 1e-16, 1e-16];
        let large = Spline::from_control((0..2048).map(|i| Vec2::new(f64::from(i), 0.0)).collect(), 3);
        // Sampling only every fourth vertex of this zigzag gives 56,000 instead of 200,000.
        let zigzag = Spline::from_control((0..=8000).map(|i| Vec2::new(f64::from(7 * i), f64::from(24 * (i % 2)))).collect(), 1);
        // Even sampling every span boundary misses this cubic's first bend.
        // The chords total less than 4.2, but the rise and fall alone exceed 750.
        let control = (0..4003).map(|i| Vec2::new(f64::from(i) / 1000.0, if i == 1 { 1000.0 } else { 0.0 })).collect();
        let mut cubic = Spline::from_control(control, 3);
        cubic.knots = vec![0.0; 4];
        cubic.knots.extend([1.0, 1.01]);
        cubic.knots.extend((3..4000).map(f64::from));
        cubic.knots.extend([4000.0; 4]);
        assert!(cubic.eval(0.5).y > 375.0);
        // A jump is not part of the length, even with collinear controls.
        let mut jump = Spline::from_control((0..4).map(|i| Vec2::new(f64::from(i), 0.0)).collect(), 1);
        jump.knots = vec![0.0, 0.0, 1e-16, 1e-16, 1.0, 1.0];
        for (curve, expected) in
            [(tiny, "Approx. 5.0000"), (large, "Approx. 2047.0000"), (zigzag, "Not available"), (cubic, "Not available"), (jump, "Not available")]
        {
            let mut s = Session::new();
            s.add_entity(EntityKind::Spline(curve)).unwrap();
            let (_, rows) = card(s, None);
            assert!(rows.iter().any(|(l, v)| l == "Length" && v == expected), "{rows:?}");
        }
    }

    #[test]
    fn a_line_shows_its_length_and_layer() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [30, 40]] })).unwrap();
        let (title, rows) = card(s, None);
        assert_eq!(title, "Line");
        assert!(close(number(&rows, "Length"), 30f64.hypot(40.0)), "{rows:?}");
        assert!(rows.iter().any(|(l, v)| l == "Layer" && v == "0"), "{rows:?}");
    }

    /// A line rising out of the XY plane reports its true length, not its plan length.
    #[test]
    fn a_sloped_lines_length_includes_its_rise() {
        let mut s = Session::new();
        let line = cadcraft_doc::Line { a: cadcraft_geom::Vec3::new(0.0, 0.0, 0.0), b: cadcraft_geom::Vec3::new(3.0, 0.0, 10.0) };
        s.add_entity(EntityKind::Line(line)).unwrap();
        let (_, rows) = card(s, None);
        assert!(close(number(&rows, "Length"), 3f64.hypot(10.0)), "{rows:?}");
    }

    /// A line straight up the Z axis has no plan direction, so its card shows no angle.
    #[test]
    fn a_vertical_line_shows_no_angle() {
        let mut s = Session::new();
        let line = cadcraft_doc::Line { a: cadcraft_geom::Vec3::new(5.0, 5.0, 0.0), b: cadcraft_geom::Vec3::new(5.0, 5.0, 10.0) };
        s.add_entity(EntityKind::Line(line)).unwrap();
        let (_, rows) = card(s, None);
        assert!(close(number(&rows, "Length"), 10.0), "{rows:?}");
        assert!(rows.iter().all(|(l, _)| l != "Angle"), "{rows:?}");
    }

    /// A helix gets a card, and its length is the length along the coil: a turn of radius r
    /// rising p is sqrt((2πr)² + p²) long, a little more than its circle.
    #[test]
    fn a_helix_shows_its_length_along_the_coil() {
        let mut s = Session::new();
        s.execute("helix", &json!({ "center": [0, 0], "baseRadius": 5, "topRadius": 5, "height": 12, "turns": 2 })).unwrap();
        let (title, rows) = card(s, None);
        assert_eq!(title, "Helix");
        let (r, h, turns) = (number(&rows, "Radius"), number(&rows, "Height"), number(&rows, "Turns"));
        let coil = turns * (std::f64::consts::TAU * r).hypot(h / turns);
        let length = number(&rows, "Length");
        assert!((length - coil).abs() < 0.01 * coil, "length {length}, coil {coil}");
        assert!(length > turns * std::f64::consts::TAU * r, "longer than its circles");
    }

    /// A 3D polyline's length is measured along it, not in plan: a closed path up one side of a
    /// box and back is longer than its plan, by the rises it makes.
    #[test]
    fn a_3d_polylines_length_includes_its_rises() {
        let mut s = Session::new();
        let v = |x, y, z| cadcraft_geom::Vec3::new(x, y, z);
        let p = cadcraft_doc::Polyline3d { points: vec![v(0.0, 0.0, 0.0), v(30.0, 0.0, 0.0), v(30.0, 0.0, 40.0)], closed: true };
        s.add_entity(EntityKind::Polyline3d(p)).unwrap();
        let (_, rows) = card(s, None);
        assert!(close(number(&rows, "Length"), 30.0 + 40.0 + 50.0), "{rows:?}");
    }

    #[test]
    fn a_circles_diameter_is_twice_its_radius_and_its_area_matches() {
        let mut s = Session::new();
        s.execute("circle", &json!({ "center": [0, 0], "radius": 10 })).unwrap();
        let (_, rows) = card(s, None);
        let r = number(&rows, "Radius");
        assert!(close(number(&rows, "Diameter"), 2.0 * r), "{rows:?}");
        assert!(close(number(&rows, "Area"), std::f64::consts::PI * r * r), "{rows:?}");
    }

    /// A hatch's area is what its island style fills (#4519): an island inside an island is filled
    /// again under Normal, left out under Outer, and no island is cut out under Ignore.
    #[test]
    fn a_hatchs_area_is_what_its_island_style_fills() {
        let sides = [100.0, 60.0, 20.0];
        let area = |style: u8| {
            let mut s = Session::new();
            for side in sides {
                let (lo, hi) = (50.0 - side / 2.0, 50.0 + side / 2.0);
                s.execute("rectang", &json!({ "p1": [lo, lo], "p2": [hi, hi] })).unwrap();
            }
            s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "SOLID" })).unwrap();
            let hatch = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).map(|e| e.handle);
            let h = hatch.expect("a hatch");
            s.doc_mut()
                .unwrap()
                .modify_entity(h, |e| {
                    let EntityKind::Hatch(hatch) = &mut e.kind else { panic!("not a hatch") };
                    assert_eq!(hatch.loops.iter().filter(|l| !l.outer).count(), 2, "both inner squares are islands");
                    hatch.style = style;
                })
                .unwrap();
            let app = CadApp::new(s, crate::Services::default());
            number(&describe(&app, h, None).unwrap().1, "Area")
        };
        let [outer, island, inner] = sides.map(|side| side * side);
        for (name, style, want) in [("Normal", 0, outer - island + inner), ("Outer", 1, outer - island), ("Ignore", 2, outer)] {
            let got = area(style);
            assert!(close(got, want), "{name}: the card shows {got}, the hatch fills {want}");
        }
    }

    /// An island drawn against an edge of the outer loop is cut out whichever corner it starts at, and
    /// a hatch with no loop marked outer (as some files have) shows its area too.
    #[test]
    fn a_hatchs_area_with_an_island_on_the_edge_and_with_no_outer_loop() {
        let area = |start: usize, marked: bool| {
            let mut s = Session::new();
            for (p1, p2) in [([0, 0], [10, 10]), ([2, 4], [8, 6])] {
                s.execute("rectang", &json!({ "p1": p1, "p2": p2 })).unwrap();
            }
            s.execute("hatch", &json!({ "points": [[1, 1]], "pattern": "SOLID" })).unwrap();
            let h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle;
            s.doc_mut()
                .unwrap()
                .modify_entity(h, |e| {
                    let EntityKind::Hatch(hatch) = &mut e.kind else { panic!("not a hatch") };
                    for l in &mut hatch.loops {
                        if !l.outer {
                            l.vertices.iter_mut().for_each(|v| v.p.y += 4.0);
                            l.vertices.rotate_left(start);
                        }
                        l.outer &= marked;
                    }
                })
                .unwrap();
            number(&describe(&CadApp::new(s, crate::Services::default()), h, None).unwrap().1, "Area")
        };
        for (start, marked) in (0..4).flat_map(|i| [(i, true), (i, false)]) {
            let got = area(start, marked);
            assert!(close(got, 88.0), "from corner {start}, outer marked {marked}: the card shows {got}");
        }
    }

    /// The card is worked out in a frame of the canvas, so a hatch with too many loops to measure at once
    /// has no area on it, and AREA still measures it.
    #[test]
    fn a_hatch_of_thousands_of_islands_has_a_card_without_an_area() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "SOLID" })).unwrap();
        let h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle;
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                let EntityKind::Hatch(hatch) = &mut e.kind else { panic!("not a hatch") };
                let square = hatch.loops[0].clone();
                hatch.loops = (0..5000)
                    .map(|i| {
                        let mut l = square.clone();
                        l.vertices.iter_mut().for_each(|v| v.p.x += f64::from(i) * 20.0);
                        l
                    })
                    .collect();
            })
            .unwrap();
        let measured = s.execute("area", &json!({ "handle": h.hex() })).unwrap();
        assert!(close(measured["area"].as_f64().unwrap(), 5000.0 * 100.0), "{measured}");
        let rows = describe(&CadApp::new(s, crate::Services::default()), h, None).unwrap().1;
        assert!(!rows.is_empty() && rows.iter().all(|(name, _)| name != "Area"), "{rows:?}");
    }

    /// Passing over an object works nothing out: the card's rows are made only once the cursor has
    /// rested for the delay, and moving on the object starts the wait again without making them again.
    #[test]
    fn a_card_is_worked_out_only_once_the_cursor_rests() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "SOLID" })).unwrap();
        let h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle;
        let mut app = CadApp::new(s, crate::Services::default());
        app.canvas.hover = Some(h);
        let at = Pos2::new(100.0, 100.0);
        update(&mut app, 0.0, at, None);
        assert!(app.canvas.hover_details().is_none(), "nothing is worked out on arriving");
        update(&mut app, DELAY / 2.0, at, None);
        assert!(app.canvas.hover_details().is_none(), "nor before the delay is over");
        // Moving restarts the wait.
        update(&mut app, DELAY, at + vec2(50.0, 0.0), None);
        update(&mut app, DELAY * 1.5, at + vec2(50.0, 0.0), None);
        assert!(app.canvas.hover_details().is_none(), "the wait started again where the cursor stopped");
        update(&mut app, DELAY * 2.0, at + vec2(50.0, 0.0), None);
        let rows = app.canvas.hover_details().expect("a card once the cursor has rested").1.to_vec();
        assert!(rows.iter().any(|(l, _)| l == "Area"), "{rows:?}");
        // Moving along the object keeps the card it has, hidden until the cursor rests again.
        update(&mut app, DELAY * 2.1, at, None);
        assert_eq!(app.canvas.hover_details().map(|c| c.1.to_vec()), Some(rows));
        assert!(app.canvas.hover_details.as_ref().is_some_and(|t| t.since > DELAY * 2.0), "the wait started again");
    }

    /// The segment row follows the cursor: on a 100 × 40 rectangle, resting on a short side
    /// gives a shorter segment than resting on a long side, and both are part of the total.
    #[test]
    fn a_polylines_card_follows_the_segment_under_the_cursor() {
        let segment = |at: Vec2| {
            let mut s = Session::new();
            s.execute("pline", &json!({ "points": [[0, 0], [100, 0], [100, 40], [0, 40]], "closed": true })).unwrap();
            let (_, rows) = card(s, Some(at));
            let seg = rows.iter().find(|(l, _)| l.starts_with("Segment")).map(|(_, v)| v.trim().parse::<f64>().unwrap()).expect("a segment row");
            (seg, number(&rows, "Length"), number(&rows, "Area"))
        };
        let (short, total, area) = segment(Vec2::new(100.0, 20.0));
        let (long, _, _) = segment(Vec2::new(50.0, 0.0));
        assert!(short < long, "short side {short}, long side {long}");
        assert!(close(2.0 * (short + long), total), "sides {short} + {long}, total {total}");
        assert!(close(area, short * long), "area {area}");
    }

    /// A card flipped to the left of a cursor near the middle of a narrow drawing area slides
    /// back inside it instead of being cut off; a card already inside stays where it is.
    #[test]
    fn a_card_is_kept_inside_the_drawing_area() {
        let clip = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 300.0));
        let flipped = Rect::from_min_size(Pos2::new(-68.0, 40.0), vec2(200.0, 80.0));
        let kept = keep_inside(flipped, clip);
        assert!(clip.contains_rect(kept), "{kept:?}");
        assert_eq!(kept.size(), flipped.size());
        let inside = Rect::from_min_size(Pos2::new(20.0, 20.0), vec2(100.0, 50.0));
        assert_eq!(keep_inside(inside, clip), inside);
    }

    #[test]
    fn long_text_is_shortened_to_one_line() {
        assert!(short("abcdef", 3).chars().count() <= 4);
        assert!(!short("one\ntwo", 32).contains('\n'));
        assert_eq!(short("short", 32), "short");
    }
}
