//! Object details on hover: after the cursor rests briefly on an object that a click would pick,
//! a small card beside it shows what matters for that kind of object (a line's length and angle,
//! a circle's radius and area, a polyline's total and the segment under the cursor, …) and its
//! layer. Options ▸ Selection turns it off (`hoverDetails`).

use super::{CadApp, Handle, Pos2, Rect, Stroke, Tokens, vec2};
use cadcraft_doc::{DimKind, EntityKind};
use cadcraft_geom::Vec2;

/// How long the cursor rests on an object before its card shows, in seconds.
const DELAY: f64 = 0.4;

/// The details card for one hovered object.
#[derive(Clone, Debug, PartialEq)]
pub struct HoverTip {
    handle: Handle,
    /// The polyline segment under the cursor, when that changes what the card says.
    segment: Option<usize>,
    /// When the cursor came to rest on `handle` (egui time, seconds).
    since: f64,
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

/// The polyline segment nearest `at` (world), with its length.
fn segment_at(p: &cadcraft_geom::Polyline, at: Vec2) -> Option<(usize, f64)> {
    let segs = p.segments();
    if segs.len() < 2 {
        return None;
    }
    segs.iter().enumerate().map(|(i, s)| (i, s.closest(at).dist(at), s.len())).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _, l)| (i, l))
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
            let d = l.b.xy() - l.a.xy();
            rows.push(row(crate::tl!("Length"), f.len(d.len())));
            rows.push(row(crate::tl!("Angle"), f.dir(d.angle())));
            rows.push(row(crate::tl!("Delta X"), f.len(d.x)));
            rows.push(row(crate::tl!("Delta Y"), f.len(d.y)));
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
            if let Some((i, l)) = at.and_then(|at| segment_at(&g, at)) {
                rows.push((crate::tf!("Segment {n}", n = i + 1), f.len(l)));
                segment = Some(i);
            }
        }
        EntityKind::Polyline3d(_) | EntityKind::Spline(_) | EntityKind::Helix(_) => rows.push(row(crate::tl!("Length"), f.len(curve_len()?))),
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
            let s = if i.scale.x == i.scale.y { f.len(i.scale.x) } else { format!("{} × {}", f.len(i.scale.x), f.len(i.scale.y)) };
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
            let area: f64 = hx
                .loops
                .iter()
                .map(|lp| {
                    let a = cadcraft_geom::Polyline { vertices: lp.vertices.clone(), closed: true }.area().abs();
                    if lp.outer { a } else { -a }
                })
                .sum();
            if area.is_finite() && area > 0.0 && hx.loops.iter().any(|lp| lp.outer) {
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

/// Keep the card in step with the hovered object; work it out again only when the object (or the
/// polyline segment under the cursor) changes.
pub(super) fn update(app: &mut CadApp, now: f64, at: Option<Vec2>) {
    // Only between commands: while a command asks for objects, the card would cover what is picked.
    let idle = app.session.running.is_none();
    let hover = app.canvas.hover.filter(|_| app.options.hover_details && idle && app.canvas.cycle.is_none());
    let Some(h) = hover else {
        app.canvas.hover_details = None;
        return;
    };
    let same_object = app.canvas.hover_details.as_ref().is_some_and(|t| t.handle == h);
    let since = if same_object { app.canvas.hover_details.as_ref().map_or(now, |t| t.since) } else { now };
    // A polyline's card follows the segment under the cursor; other cards never change.
    if same_object && app.canvas.hover_details.as_ref().is_some_and(|t| t.segment.is_none()) {
        return;
    }
    let next = describe(app, h, at);
    if same_object && next.as_ref().map(|n| n.2) == app.canvas.hover_details.as_ref().map(|t| t.segment) {
        return;
    }
    app.canvas.hover_details = next.map(|(title, rows, segment)| HoverTip { handle: h, segment, since, title, rows });
}

/// Paint the card below and right of the cursor at `at`, once it has rested for [`DELAY`].
pub(super) fn draw(app: &CadApp, p: &egui::Painter, at: Pos2, now: f64) {
    let Some(tip) = &app.canvas.hover_details else { return };
    let wait = tip.since + DELAY - now;
    if wait > 0.0 {
        p.ctx().request_repaint_after(std::time::Duration::from_secs_f64(wait));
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

    #[test]
    fn a_line_shows_its_length_and_layer() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [30, 40]] })).unwrap();
        let (title, rows) = card(s, None);
        assert_eq!(title, "Line");
        assert!(close(number(&rows, "Length"), 30f64.hypot(40.0)), "{rows:?}");
        assert!(rows.iter().any(|(l, v)| l == "Layer" && v == "0"), "{rows:?}");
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
        assert!(2.0 * (short + long) - total < 1e-3, "sides {short} + {long}, total {total}");
        assert!(close(area, short * long), "area {area}");
    }

    #[test]
    fn long_text_is_shortened_to_one_line() {
        assert!(short("abcdef", 3).chars().count() <= 4);
        assert!(!short("one\ntwo", 32).contains('\n'));
        assert_eq!(short("short", 32), "short");
    }
}
