//! Parametric display: geometric constraint bars and dynamic dimensional constraints drawn over
//! the canvas (from the engine's `constraints.inspect`), inline editing of a dimensional
//! constraint's expression, the degrees of freedom left (`constraints.dof`: a status strip on
//! each constraint bar and a summary on the canvas), and the Parameters Manager.
//!
//! Every edit runs an engine command (`parameters {name, expr}` / `{delete}`); this module only
//! draws and collects input.

use cadcraft_doc::{ConstraintKind, DistAxis, Drawing, EntityKind, GeomRef, Handle, Sub};
use cadcraft_geom::Vec2;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::runtime::focus::FocusRequest;
use craft::ui::style::TypeRole;
use craft::ui::text::TextField;
use egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, pos2, vec2};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::CadApp;
use crate::canvas::Xf;
use crate::theme::Tokens;

/// One constraint as reported by `constraints.inspect` (`glyphs`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Glyph {
    pub id: u32,
    pub kind: String,
    pub dimensional: bool,
    pub handles: Vec<String>,
    pub anchors: Vec<Vec2>,
    pub name: String,
    pub expr: String,
    pub value: Option<f64>,
    pub satisfied: bool,
}

/// Degrees of freedom of one constrained object (`constraints.dof`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ObjectDof {
    pub handle: String,
    pub dof: Option<usize>,
    /// `under`, `fully`, `over` or `unknown`.
    pub status: String,
}

/// The drawing's degrees of freedom as `constraints.dof` reports them.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Dof {
    pub dof: Option<usize>,
    pub status: String,
    pub objects: Vec<ObjectDof>,
}

/// What a DOF status reads as, and its colour (`None`: nothing to say).
fn dof_text(status: &str, dof: Option<usize>) -> Option<(String, Color32)> {
    match (status, dof) {
        ("fully", _) => Some((crate::tf!("Degrees of freedom: {n}", n = 0), Color32::from_rgb(0x4c, 0xaf, 0x50))),
        ("over", _) => Some((crate::tl!("Over-constrained").to_string(), Color32::from_rgb(0xff, 0x8a, 0x6a))),
        ("under", Some(n)) => Some((crate::tf!("Degrees of freedom: {n}", n = n), Color32::from_rgb(0x9f, 0xb6, 0xd6))),
        _ => None,
    }
}

/// The dimensional constraint whose expression is being edited inline on the canvas.
#[derive(Clone)]
struct InlineEdit {
    /// Active drawing (`DocState::uid`) when editing started; switching drawings drops the edit.
    uid: u64,
    name: String,
    original: String,
    buf: String,
    at: Pos2,
    opened_at: u64,
    needs_focus: bool,
}

/// Per-drawing-revision cache of the constraint glyphs (inspect is not free on big drawings).
#[derive(Default)]
pub struct Cache {
    key: Option<(u64, u64, usize)>,
    glyphs: Vec<Glyph>,
    dof: Dof,
    editing: Option<InlineEdit>,
    /// True on the frame the inline editor rendered, so `cmdline::keyboard` later in the same frame
    /// does not also handle Enter after it closes (repeating `last_command`, e.g. Undo).
    took_keyboard: bool,
}

fn doc_key(app: &CadApp) -> Option<(u64, u64, usize)> {
    let st = app.session.state().ok()?;
    Some((st.uid, st.revision, std::sync::Arc::as_ptr(&st.doc) as usize))
}

fn refresh(app: &mut CadApp) {
    let key = doc_key(app);
    if key.is_none() || app.canvas.param.key == key {
        return;
    }
    app.canvas.param.key = key;
    app.canvas.param.glyphs.clear();
    app.canvas.param.dof = Dof::default();
    if app.session.doc().is_ok_and(|d| d.constraints.is_empty()) {
        return;
    }
    if let Ok(v) = app.session.execute("constraints.inspect", &json!({}))
        && let Some(g) = v.get("glyphs")
    {
        app.canvas.param.glyphs = serde_json::from_value(g.clone()).unwrap_or_default();
    }
    // Every constrained object (an empty list: not the selection).
    if let Ok(v) = app.session.execute("constraints.dof", &json!({ "handles": [] })) {
        app.canvas.param.dof = serde_json::from_value(v).unwrap_or_default();
    }
}

// ---------------- geometry of constraint references ----------------

fn ent_kind(d: &Drawing, h: Handle) -> Option<&EntityKind> {
    d.entity(h).map(|e| &e.kind)
}

fn poly_vertex(p: &cadcraft_doc::LwPolyline, i: u32) -> Option<Vec2> {
    p.vertices.get(usize::try_from(i).ok()?).map(|v| v.p)
}

fn ref_point(d: &Drawing, r: &GeomRef) -> Option<Vec2> {
    let k = ent_kind(d, r.handle)?;
    match (k, r.sub) {
        (EntityKind::Line(l), Sub::Start) => Some(l.a.xy()),
        (EntityKind::Line(l), Sub::End) => Some(l.b.xy()),
        (EntityKind::Line(l), Sub::Mid) => Some(l.a.xy().mid(l.b.xy())),
        (EntityKind::Arc(a), s) => {
            let g = cadcraft_geom::Arc::new(a.center.xy(), a.radius, a.start, a.end);
            match s {
                Sub::Start => Some(g.start_point()),
                Sub::End => Some(g.end_point()),
                Sub::Mid => Some(g.mid_point()),
                _ => Some(g.center),
            }
        }
        (EntityKind::Circle(c), _) => Some(c.center.xy()),
        (EntityKind::Point(p), _) => Some(p.p.xy()),
        (EntityKind::LwPolyline(p), Sub::Vertex(i)) => poly_vertex(p, i),
        _ => ref_line(d, r).map(|(a, b)| a.mid(b)),
    }
}

fn ref_line(d: &Drawing, r: &GeomRef) -> Option<(Vec2, Vec2)> {
    match (ent_kind(d, r.handle)?, r.sub) {
        (EntityKind::Line(l), Sub::Whole) => Some((l.a.xy(), l.b.xy())),
        (EntityKind::LwPolyline(p), Sub::Segment(i)) => {
            let n = p.vertices.len();
            let a = poly_vertex(p, i)?;
            let j = usize::try_from(i).ok()?.checked_add(1)?;
            let b = if j < n {
                p.vertices.get(j)?.p
            } else if p.closed {
                p.vertices.first()?.p
            } else {
                return None;
            };
            Some((a, b))
        }
        _ => None,
    }
}

fn ref_circle(d: &Drawing, r: &GeomRef) -> Option<(Vec2, f64)> {
    match ent_kind(d, r.handle)? {
        EntityKind::Circle(c) => Some((c.center.xy(), c.radius)),
        EntityKind::Arc(a) => Some((a.center.xy(), a.radius)),
        _ => None,
    }
}

// ---------------- glyph drawing ----------------

/// Draw a constraint type's glyph into `r` (code-drawn; no image assets).
pub fn paint_glyph(p: &egui::Painter, r: Rect, kind: &str, c: Color32) {
    let s = Stroke::new(1.4, c);
    let at = |x: f32, y: f32| pos2(r.left() + r.width() * x / 16.0, r.top() + r.height() * y / 16.0);
    let k = r.width() / 16.0;
    match kind {
        "Coincident" => {
            p.line_segment([at(2.0, 13.0), at(8.0, 8.0)], s);
            p.line_segment([at(8.0, 8.0), at(14.0, 12.0)], s);
            p.circle_filled(at(8.0, 8.0), 2.4 * k, c);
        }
        "Parallel" => {
            p.line_segment([at(3.0, 13.0), at(9.0, 3.0)], s);
            p.line_segment([at(7.0, 13.0), at(13.0, 3.0)], s);
        }
        "Perpendicular" => {
            p.line_segment([at(8.0, 3.0), at(8.0, 13.0)], s);
            p.line_segment([at(2.5, 13.0), at(13.5, 13.0)], s);
        }
        "Horizontal" => {
            p.line_segment([at(2.0, 8.0), at(14.0, 8.0)], s);
            p.line_segment([at(2.0, 5.0), at(2.0, 11.0)], s);
            p.line_segment([at(14.0, 5.0), at(14.0, 11.0)], s);
        }
        "Vertical" => {
            p.line_segment([at(8.0, 2.0), at(8.0, 14.0)], s);
            p.line_segment([at(5.0, 2.0), at(11.0, 2.0)], s);
            p.line_segment([at(5.0, 14.0), at(11.0, 14.0)], s);
        }
        "Tangent" => {
            p.circle_stroke(at(8.0, 10.0), 4.0 * k, s);
            p.line_segment([at(1.5, 5.6), at(14.5, 5.6)], s);
        }
        "Smooth" => {
            let pts: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let t = i as f32 / 12.0;
                    at(2.0 + 12.0 * t, 8.0 - 4.5 * (t * std::f32::consts::TAU).sin())
                })
                .collect();
            p.add(Shape::line(pts, s));
        }
        "Collinear" => {
            p.line_segment([at(2.0, 13.0), at(14.0, 3.0)], s);
            for (x, y) in [(4.0, 11.3), (8.0, 8.0), (12.0, 4.7)] {
                p.circle_filled(at(x, y), 1.6 * k, c);
            }
        }
        "Concentric" => {
            p.circle_stroke(at(8.0, 8.0), 6.0 * k, s);
            p.circle_stroke(at(8.0, 8.0), 2.6 * k, s);
        }
        "Equal" => {
            p.line_segment([at(3.0, 6.0), at(13.0, 6.0)], Stroke::new(1.6, c));
            p.line_segment([at(3.0, 10.5), at(13.0, 10.5)], Stroke::new(1.6, c));
        }
        "Symmetric" => {
            for y in [2.0, 6.0, 10.0] {
                p.line_segment([at(8.0, y), at(8.0, y + 2.4)], s);
            }
            p.add(Shape::convex_polygon(vec![at(6.5, 4.0), at(6.5, 12.0), at(1.5, 8.0)], c, Stroke::NONE));
            p.add(Shape::convex_polygon(vec![at(9.5, 4.0), at(14.5, 8.0), at(9.5, 12.0)], c, Stroke::NONE));
        }
        "Fix" => lock(p, r, c),
        _ => {
            p.circle_stroke(r.center(), 5.0 * k, s);
        }
    }
}

/// A small padlock.
pub fn lock(p: &egui::Painter, r: Rect, c: Color32) {
    let k = r.width() / 16.0;
    let body = Rect::from_min_max(pos2(r.left() + 3.5 * k, r.top() + 7.0 * k), pos2(r.left() + 12.5 * k, r.top() + 14.0 * k));
    p.rect_filled(body, 1.0, c);
    let pts: Vec<Pos2> = (0..=10)
        .map(|i| {
            let a = std::f32::consts::PI * i as f32 / 10.0;
            pos2(r.left() + (8.0 + 3.0 * a.cos()) * k, r.top() + (7.0 - 4.0 * a.sin()) * k)
        })
        .collect();
    p.add(Shape::line(pts, Stroke::new(1.4 * k.max(0.8), c)));
}

fn arrow(p: &egui::Painter, tip: Pos2, from: Pos2, c: Color32) {
    let d = tip - from;
    let l = d.length().max(1e-3);
    let u = d / l;
    let n = vec2(-u.y, u.x);
    p.add(Shape::convex_polygon(vec![tip, tip - u * 8.0 + n * 2.5, tip - u * 8.0 - n * 2.5], c, Stroke::NONE));
}

// ---------------- the canvas overlay ----------------

/// What the overlay asked for this frame.
enum Act {
    Edit(String, String, Pos2),
}

/// Draw constraint bars and dynamic constraints. `xf` maps model space to the screen.
struct DimensionalContext<'a> {
    doc: &'a Drawing,
    settings: &'a cadcraft_doc::ParametricSettings,
    glyphs: &'a [Glyph],
    xf: &'a Xf,
    painter: &'a egui::Painter,
    ui: &'a mut egui::Ui,
    tokens: Tokens,
    units: (i64, i64),
    /// Clickable only when idle (no active command or LISP prompt, and no selection window open),
    /// so picks during a prompt still reach the drawing (matches `viewcube::ucs_icon`).
    interactive: bool,
}

fn draw_dimensional_constraints(frame: DimensionalContext<'_>) -> Option<Act> {
    let DimensionalContext { doc: d, settings: set, glyphs, xf, painter, ui, tokens: t, units: (lu, lp), interactive } = frame;
    let mut act = None;
    // ----- dynamic (dimensional) constraints -----
    let dim_c = Color32::from_rgb(0x9f, 0xb6, 0xd6);
    let off_px: f32 = 26.0;
    let off = f64::from(off_px) / xf.scale.max(1e-300);
    for c in d.constraints.iter().filter(|c| c.kind.is_dimensional()).take(2000) {
        let shown = set.dims_visible != c.refs.iter().any(|r| set.dim_exceptions.contains(&r.handle));
        if !shown {
            continue;
        }
        let g = glyphs.iter().find(|g| g.id == c.id);
        let value = g.and_then(|g| g.value);
        // A plain number shows the formatted value; an expression shows itself (`d2=d1/2`).
        let label_value = match (c.expr.trim().parse::<f64>().is_ok(), value) {
            (true, Some(v)) if c.kind == ConstraintKind::Angular => format!("{}°", trim_num(v, 2)),
            (true, Some(v)) => cadcraft_engine::units::format_distance(v, lu, lp),
            _ => c.expr.clone(),
        };
        let label = format!("{}={}", c.name, label_value);
        let ok = g.is_none_or(|g| g.satisfied);
        let col = if ok { dim_c } else { Color32::from_rgb(0xff, 0x8a, 0x6a) };
        let st = Stroke::new(1.0, col);
        // Where the label goes (screen) and the dimension graphics.
        let mut label_at: Option<Pos2> = None;
        match c.kind {
            ConstraintKind::Distance(axis) => {
                let (p1, p2) = match (c.refs.first(), c.refs.get(1)) {
                    (Some(a), Some(b)) => match (ref_point(d, a), ref_point(d, b)) {
                        (Some(p), Some(q)) => (p, q),
                        _ => continue,
                    },
                    (Some(a), None) => match ref_line(d, a) {
                        Some(l) => l,
                        None => continue,
                    },
                    _ => continue,
                };
                let (q1, q2) = match axis {
                    DistAxis::Horizontal => {
                        let y = p1.y.max(p2.y) + off;
                        (Vec2::new(p1.x, y), Vec2::new(p2.x, y))
                    }
                    DistAxis::Vertical => {
                        let x = p1.x.max(p2.x) + off;
                        (Vec2::new(x, p1.y), Vec2::new(x, p2.y))
                    }
                    DistAxis::Aligned => {
                        let dir = p2 - p1;
                        if dir.len() < 1e-12 {
                            continue;
                        }
                        let mut n = dir.normalized().perp();
                        // Keep the dimension above/left of the object.
                        if n.y < -1e-9 || (n.y.abs() <= 1e-9 && n.x > 0.0) {
                            n = n * -1.0;
                        }
                        (p1 + n * off, p2 + n * off)
                    }
                };
                let (s1, s2, e1, e2) = (xf.to_screen(p1), xf.to_screen(p2), xf.to_screen(q1), xf.to_screen(q2));
                for (a, b) in [(s1, e1), (s2, e2)] {
                    let v = b - a;
                    let ext = if v.length() > 1e-3 { b + v.normalized() * 4.0 } else { b };
                    p_line(painter, a, ext, st);
                }
                p_line(painter, e1, e2, st);
                if (e2 - e1).length() > 18.0 {
                    arrow(painter, e1, e2, col);
                    arrow(painter, e2, e1, col);
                }
                label_at = Some(e1 + (e2 - e1) * 0.5);
            }
            ConstraintKind::Radius | ConstraintKind::Diameter => {
                let Some((cen, r)) = c.refs.first().and_then(|r| ref_circle(d, r)) else { continue };
                let u = Vec2::new(std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2);
                let edge = xf.to_screen(cen + u * r);
                let start = if c.kind == ConstraintKind::Diameter { xf.to_screen(cen - u * r) } else { xf.to_screen(cen) };
                p_line(painter, start, edge, st);
                arrow(painter, edge, start, col);
                if c.kind == ConstraintKind::Diameter {
                    arrow(painter, start, edge, col);
                }
                label_at = Some(edge + vec2(18.0, -12.0));
            }
            ConstraintKind::Angular => {
                let (Some(l1), Some(l2)) = (c.refs.first().and_then(|r| ref_line(d, r)), c.refs.get(1).and_then(|r| ref_line(d, r))) else {
                    continue;
                };
                let Some(o) = intersect(l1, l2) else { continue };
                let far = |l: (Vec2, Vec2)| if l.0.dist(o) > l.1.dist(o) { l.0 } else { l.1 };
                let (a1, a2) = ((far(l1) - o).angle(), (far(l2) - o).angle());
                let mut sweep = a2 - a1;
                while sweep > std::f64::consts::PI {
                    sweep -= std::f64::consts::TAU;
                }
                while sweep < -std::f64::consts::PI {
                    sweep += std::f64::consts::TAU;
                }
                let rad = off * 1.6;
                let pts: Vec<Pos2> = (0..=24).map(|i| xf.to_screen(Vec2::polar(o, rad, a1 + sweep * f64::from(i) / 24.0))).collect();
                if let (Some(&f), Some(&l)) = (pts.first(), pts.last()) {
                    painter.add(Shape::line(pts.clone(), st));
                    if let (Some(&f2), Some(&l2)) = (pts.get(2), pts.get(pts.len().saturating_sub(3))) {
                        arrow(painter, f, f2, col);
                        arrow(painter, l, l2, col);
                    }
                }
                label_at = Some(xf.to_screen(Vec2::polar(o, rad * 1.35, a1 + sweep / 2.0)));
            }
            _ => {}
        }
        let Some(at) = label_at else { continue };
        if !xf.rect.expand(40.0).contains(at) {
            continue;
        }
        // The label: lock icon + `name=value`.
        let galley = painter.layout_no_wrap(label.clone(), crate::theme::small(), col);
        let size = galley.size() + vec2(22.0, 4.0);
        let r = Rect::from_center_size(at, size);
        painter.rect_filled(r, 2.0, t.canvas.gamma_multiply(0.85));
        lock(painter, Rect::from_min_size(r.min + vec2(3.0, (r.height() - 13.0) / 2.0), vec2(13.0, 13.0)), col);
        painter.galley(r.min + vec2(19.0, 2.0), galley, col);
        // Sense drag as well as click so the canvas underneath (which uses `click_and_drag`) does
        // not stay hovered over the label, start selection windows on click, or steal double-clicks.
        let sense = if interactive { Sense::click_and_drag() } else { Sense::hover() };
        let mut resp = ui.interact(r, ui.scope_id().with(("dimcon", c.id)), sense);
        if interactive {
            resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.double_clicked() {
                act = Some(Act::Edit(c.name.clone(), c.expr.clone(), r.left_center()));
            }
        }
        resp.on_hover_text(crate::tf!(
            "{kind} constraint {name} = {expression}  (double-click to edit)",
            kind = crate::i18n::t(c.kind.name()),
            name = c.name,
            expression = c.expr
        ));
    }
    act
}

fn draw_geometric_constraints(app: &CadApp, ui: &mut egui::Ui, painter: &egui::Painter, xf: &Xf, t: Tokens) {
    let Ok(d) = app.session.doc() else { return };
    let set = &d.parametric.settings;
    let glyphs = &app.canvas.param.glyphs;
    // ----- geometric constraint bars -----
    let mut bars: Vec<(Handle, Vec2, Vec<(&str, u32)>)> = Vec::new();
    let mut dots: Vec<Vec2> = Vec::new();
    for g in glyphs.iter().filter(|g| !g.dimensional).take(5000) {
        let hs: Vec<Handle> = g.handles.iter().filter_map(|h| Handle::parse_hex(h)).collect();
        if g.kind == "Coincident" {
            if let Some(a) = g.anchors.first()
                && hs.iter().any(|h| set.bars_visible != set.bar_exceptions.contains(h))
            {
                dots.push(*a);
            }
            continue;
        }
        let aligned = g.anchors.len() == hs.len();
        let mut seen: Vec<Handle> = Vec::new();
        for (i, h) in hs.iter().enumerate() {
            if seen.contains(h) || set.bars_visible == set.bar_exceptions.contains(h) {
                continue;
            }
            seen.push(*h);
            let anchor = if aligned { g.anchors.get(i) } else { g.anchors.first() };
            let Some(anchor) = anchor.copied() else { continue };
            match bars.iter_mut().find(|b| b.0 == *h) {
                Some(b) => b.2.push((g.kind.as_str(), g.id)),
                None => bars.push((*h, anchor, vec![(g.kind.as_str(), g.id)])),
            }
        }
    }
    let alpha = 1.0 - f32::from(set.bar_transparency.min(90)) / 100.0 * 0.75;
    for a in &dots {
        let sp = xf.to_screen(*a);
        if xf.rect.contains(sp) {
            let r = Rect::from_center_size(sp, vec2(6.0, 6.0));
            painter.rect_filled(r, 0.0, Color32::from_rgb(0x3d, 0x8b, 0xfd).gamma_multiply(alpha.max(0.5)));
        }
    }
    let cell = 18.0;
    let mut placed: Vec<Rect> = Vec::new();
    for (h, anchor, kinds) in &bars {
        let sp = xf.to_screen(*anchor);
        if !xf.rect.contains(sp) {
            continue;
        }
        let n = kinds.len().min(16) as f32;
        let od = app.canvas.param.dof.objects.iter().find(|o| Handle::parse_hex(&o.handle) == Some(*h));
        let status = od.and_then(|o| dof_text(&o.status, o.dof));
        let strip = if status.is_some() { 6.0 } else { 0.0 };
        let mut r = Rect::from_min_size(sp + vec2(8.0, 8.0), vec2(n * cell + 4.0 + strip, cell + 4.0));
        for _ in 0..12 {
            if placed.iter().any(|p| p.intersects(r)) {
                r = r.translate(vec2(0.0, cell + 6.0));
            } else {
                break;
            }
        }
        placed.push(r);
        let fill = Color32::from_rgb(0xb9, 0xbe, 0xc6).gamma_multiply(alpha);
        painter.rect_filled(r, 4.0, fill);
        painter.rect_stroke(r, 4.0, Stroke::new(1.0, Color32::from_rgb(0x6e, 0x75, 0x80).gamma_multiply(alpha)), egui::StrokeKind::Inside);
        for (i, (kind, id)) in kinds.iter().take(16).enumerate() {
            let cr = Rect::from_min_size(r.min + vec2(2.0 + i as f32 * cell, 2.0), vec2(cell, cell));
            let resp = ui.interact(cr, ui.scope_id().with(("cbar", h.0, *id)), Sense::hover());
            if resp.hovered() {
                painter.rect_filled(cr.shrink(1.0), 3.0, Color32::from_rgb(0xf2, 0xf4, 0xf7));
            }
            paint_glyph(painter, cr.shrink(2.0), kind, Color32::from_rgb(0x26, 0x2b, 0x33));
            resp.on_hover_text(crate::tf!("{kind} (constraint {id})", kind = crate::i18n::t(kind), id = id));
        }
        // The object's constraint state: a coloured strip at the end of its bar.
        if let Some((text, col)) = status {
            let sr = Rect::from_min_max(pos2(r.right() - strip - 1.0, r.top() + 3.0), pos2(r.right() - 2.0, r.bottom() - 3.0));
            painter.rect_filled(sr, 2.0, col.gamma_multiply(alpha.max(0.5)));
            ui.interact(sr.expand(2.0), ui.scope_id().with(("cbar_dof", h.0)), Sense::hover()).on_hover_text(text);
        }
    }
    // The drawing's constraint state.
    if let Some((text, col)) = dof_text(&app.canvas.param.dof.status, app.canvas.param.dof.dof)
        && (set.bars_visible || !set.bar_exceptions.is_empty())
    {
        let galley = painter.layout_no_wrap(text, crate::theme::small(), col);
        let at = pos2(xf.rect.left() + 96.0, xf.rect.bottom() - 10.0 - galley.size().y);
        let r = Rect::from_min_size(at, galley.size() + vec2(8.0, 4.0));
        painter.rect_filled(r, 2.0, t.canvas.gamma_multiply(0.85));
        painter.galley(at + vec2(4.0, 2.0), galley, col);
    }
}

pub fn take_keyboard(app: &mut CadApp) -> bool {
    std::mem::take(&mut app.canvas.param.took_keyboard)
}

pub fn dismiss_inline(app: &mut CadApp, ctx: &egui::Context) {
    if app.canvas.param.editing.take().is_some()
        && craft::ui::runtime::focus::is_focused(ctx, egui::Id::unique("dimcon_edit_te"))
        && let Some(widget) = ctx.memory(|m| m.focused())
    {
        ctx.memory_mut(|m| m.surrender_focus(widget));
    }
    app.canvas.param.took_keyboard = false;
}

pub fn draw_overlay(app: &mut CadApp, ui: &mut egui::Ui, painter: &egui::Painter, xf: &Xf) {
    app.canvas.param.took_keyboard = false;
    refresh(app);
    let Ok(d) = app.session.doc() else { return };
    if d.constraints.is_empty() {
        dismiss_inline(app, ui.ctx());
        return;
    }
    let t = Tokens::get();
    let set = &d.parametric.settings;
    let glyphs = &app.canvas.param.glyphs;
    let (lu, lp) = (d.header.i64("LUNITS", 2), d.header.i64("LUPREC", 4));
    let interactive = !app.session.prompting() && app.session.pending_window.is_none();
    let act =
        draw_dimensional_constraints(DimensionalContext { doc: d, settings: set, glyphs, xf, painter, ui, tokens: t, units: (lu, lp), interactive });
    draw_geometric_constraints(app, ui, painter, xf, t);
    // Not for a press that went down on another drawing.
    let act = act.filter(|_| !app.canvas.ownership.foreign());
    let _ = act_take(app, act, ui);
}

fn act_take(app: &mut CadApp, act: Option<Act>, ui: &mut egui::Ui) -> Option<()> {
    let te_id = egui::Id::unique("dimcon_edit_te");
    let uid = app.session.state().ok()?.uid;
    if let Some(Act::Edit(name, expr, at)) = act {
        let opened_at = ui.ctx().cumulative_pass_nr();
        app.canvas.param.editing = Some(InlineEdit { uid, name, original: expr.clone(), buf: expr, at, opened_at, needs_focus: true });
    }
    // The inline expression editor.
    let mut edit = app.canvas.param.editing.clone()?;
    if edit.uid != uid {
        dismiss_inline(app, ui.ctx());
        return None;
    }
    app.canvas.param.took_keyboard = true;
    let escape_blocked = crate::framework::editor_escape_blocked(app, ui.ctx());
    let mut done: Option<bool> = None;
    egui::Area::new(egui::Id::unique("dimcon_edit")).order(egui::Order::Foreground).fixed_pos(edit.at - vec2(0.0, 12.0)).show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                let caption = format!("{} =", edit.name);
                let label = Text::new(caption.clone()).show(ui);
                let mut field = TextField::new(caption, Bind::bound(&mut edit.buf))
                    .id(te_id)
                    .edit_target((uid, &edit.name, edit.opened_at))
                    .limit(None)
                    .width_chars(16)
                    .select_on_focus()
                    .submits();
                // The first pass of a new egui area only measures it. A sizing pass
                // registers no focus stops, so make the request on the first live pass.
                if edit.needs_focus && !ui.is_sizing_pass() {
                    field = field.request_focus(FocusRequest::Take);
                    edit.needs_focus = false;
                }
                // A single click followed immediately by a double click can open
                // the editor on the second release. Keep the selection through
                // the final click of that gesture, even over the new text box.
                let triple = ui.input(|i| i.pointer.button_triple_clicked(egui::PointerButton::Primary));
                let r = field.select_all(triple).show(ui);
                r.response.labelled_by(label.id);
                // The press is used up here, so the command line does not also cancel on it.
                let escaped = !escape_blocked && {
                    let taken = crate::framework::take_fresh_escape(ui.ctx());
                    taken || r.escaped || crate::framework::field_escaped(ui.ctx(), te_id)
                };
                if escaped {
                    done = Some(false);
                } else if r.submitted || r.text_lost_focus {
                    let trimmed = edit.buf.trim();
                    done = Some(!trimmed.is_empty() && trimmed != edit.original.trim());
                }
            });
        });
    });
    match done {
        Some(true) => {
            app.canvas.param.editing = None;
            let _ = app.run("parameters", json!({ "name": edit.name, "expr": edit.buf.trim() }));
        }
        Some(false) => {
            app.canvas.param.editing = None;
        }
        None => app.canvas.param.editing = Some(edit),
    }
    Some(())
}

fn p_line(p: &egui::Painter, a: Pos2, b: Pos2, s: Stroke) {
    p.line_segment([a, b], s);
}

pub(crate) fn trim_num(v: f64, prec: usize) -> String {
    let s = format!("{v:.prec$}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

fn intersect(l1: (Vec2, Vec2), l2: (Vec2, Vec2)) -> Option<Vec2> {
    let d1 = l1.1 - l1.0;
    let d2 = l2.1 - l2.0;
    let den = d1.x * d2.y - d1.y * d2.x;
    if den.abs() < 1e-12 * d1.len().max(1e-12) * d2.len().max(1e-12) {
        return None;
    }
    let w = l2.0 - l1.0;
    let t = (w.x * d2.y - w.y * d2.x) / den;
    let p = l1.0 + d1 * t;
    p.is_finite().then_some(p)
}

// ---------------- Parameters Manager ----------------

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Row {
    name: String,
    expr: String,
    value: Option<f64>,
    error: Option<String>,
    kind: String,
    description: String,
    /// A dimensional row's constraint.
    constraint: Option<u32>,
}

/// Why the Parameters Manager's last command was refused: said of the drawing as it then was
/// (`state_seen`: its uid and revision), and last shown in the egui pass `pass`.
#[derive(Clone)]
struct Refusal {
    state_seen: Option<(u64, u64)>,
    pass: u64,
    why: String,
    delete_held: bool,
}

/// The Parameters Manager (PARAMETERS): name / expression / value; edit, add, delete.
pub fn parameters_dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let rows: Vec<Row> = app
        .session
        .execute("parameters", &json!({}))
        .ok()
        .and_then(|v| v.get("parameters").cloned())
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let filter_id = egui::Id::unique("par_filter");
    let mut filter = ctx.data_mut(|d| d.get_temp::<String>(filter_id)).unwrap_or_default();
    let t = Tokens::get();
    // The command an edit or a button asks for, with its parameters. A click on Delete also ends
    // the edit that had the keyboard, so the two are kept apart and both run.
    let mut action: Option<(&str, Value)> = None;
    let mut delete: Option<(&str, Value)> = None;
    let mut delete_held = false;
    // A refusal is shown until the next command, until the drawing changes, or until a pass goes
    // by without this window, however it was closed.
    let refusal_id = egui::Id::unique("par_refusal");
    let state_seen = app.session.state().map(|st| (st.uid, st.revision)).ok();
    let pass = ctx.cumulative_pass_nr();
    let refusal = ctx.data_mut(|d| d.get_temp::<Refusal>(refusal_id)).filter(|r| r.state_seen == state_seen && r.pass + 1 >= pass);
    let held = ctx.input(|i| i.pointer.primary_down());
    ctx.data_mut(|d| match &refusal {
        Some(r) => {
            d.insert_temp(refusal_id, Refusal { pass, delete_held: r.delete_held && held, ..r.clone() });
        }
        None => {
            d.remove::<Refusal>(refusal_id);
        }
    });
    // The name being renamed in place (old name, text typed so far, opening) belongs to this
    // drawing or block. A switch drops it, even if the new drawing has a parameter of that name.
    let drawing = crate::palettes::drawing_id(app);
    let rename_id = egui::Id::unique("par_rename");
    let kept = ctx.data_mut(|d| d.get_temp::<(egui::Id, (String, String, bool))>(rename_id));
    let mut renaming = kept.filter(|(of, _)| *of == drawing).map(|(_, r)| r);
    crate::dialogs::tool(
        ctx,
        egui::Id::unique("Parameters Manager"),
        Dialog::new(crate::tl!("Parameters Manager")).opened(Bind::bound(open)).resizable(true).overlay(|layer| layer.size(vec2(560.0, 300.0))),
        |ui| {
            ui.horizontal(|ui| {
                if Button::new(crate::tl!("ƒx  New User Parameter")).show(ui).response.on_hover_text(crate::tl!("Creates a user parameter")).clicked()
                {
                    let mut n = 1;
                    while rows.iter().any(|r| r.name == format!("user{n}")) {
                        n += 1;
                    }
                    action = Some(("parameters", json!({ "name": format!("user{n}"), "expr": "1" })));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    TextField::new(crate::tl!("Search for parameter"), Bind::bound(&mut filter))
                        .placeholder(crate::tl!("Search for parameter"))
                        .limit(None)
                        .width_chars(19)
                        .keeps_on_escape()
                        .show(ui);
                });
            });
            // The line is there even with nothing to say: the table does not move under the
            // pointer, and the ids of its rows, and so the keyboard focus, stay.
            ui.scope(|ui| {
                ui.set_min_height(ui.text_style_height(&egui::TextStyle::Body));
                if let Some(r) = &refusal {
                    // Long names are cut off, not wrapped; hovering and a screen reader get it all.
                    let shown = ui.add(egui::Label::new(egui::RichText::new(&r.why).color(t.warn)).truncate());
                    // Focus stays where it was, so the refusal is announced.
                    ui.ctx().accesskit_node_builder(shown.id, |node| node.set_live(egui::accesskit::Live::Polite));
                }
            });
            crate::dialogs::rule(ui);
            let f = filter.to_ascii_lowercase();
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("par_grid").striped(true).num_columns(5).spacing(vec2(12.0, 4.0)).min_col_width(60.0).show(ui, |ui| {
                    for h in ["Name", "Expression", "Value", "Type", ""] {
                        Text::new(crate::i18n::t(h).to_string()).role(TypeRole::BodyStrong).show(ui);
                    }
                    ui.end_row();
                    for (kind, title) in [("dimensional", "Dimensional Constraint Parameters"), ("user", "User Parameters")] {
                        let group: Vec<&Row> =
                            rows.iter().filter(|r| r.kind == kind && (f.is_empty() || r.name.to_ascii_lowercase().contains(&f))).collect();
                        let heading = crate::i18n::t(title).to_string();
                        Text::new(heading.clone()).sample(heading).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                        ui.end_row();
                        for r in group {
                            if let Some((old, buf, opening)) = renaming.as_mut().filter(|(old, _, _)| *old == r.name) {
                                if let Some(name) = rename_field(ui, rename_id.with(drawing), old, buf, std::mem::take(opening)) {
                                    if !name.is_empty() && name != *old {
                                        action = Some(("parameters", json!({ "name": old.clone(), "rename": name })));
                                    }
                                    renaming = None;
                                }
                            } else {
                                let label = Button::new(r.name.clone())
                                    .id_salt(("par_name", drawing, &r.name))
                                    .variant(craft::theme::Variant::GHOST)
                                    .size(craft::theme::ControlSize::Sm)
                                    .sizing(craft::ui::contract::Sizing::Content)
                                    .align(craft::ui::primitives::HAlign::Start)
                                    .show(ui);
                                if crate::dialogs::activated_for_edit(&label) {
                                    renaming = Some((r.name.clone(), r.name.clone(), true));
                                    ui.ctx().request_repaint();
                                }
                            }
                            let id = egui::Id::unique(("par_expr", drawing, &r.name));
                            if let Some(v) = named_expression(ui, id, &r.expr, &r.name, None).filter(|text| !text.is_empty()) {
                                action = Some(("parameters", json!({ "name": r.name, "expr": v })));
                            }
                            match (&r.value, &r.error) {
                                (Some(v), _) => Text::new(trim_num(*v, 4)).show(ui),
                                (None, Some(e)) => Text::new(crate::tl!("error")).tone(Tone::Warn).show(ui).on_hover_text(e),
                                _ => Text::new("").show(ui),
                            };
                            Text::new(crate::i18n::t(if kind == "user" { "User" } else { r.description.as_str() }).to_string())
                                .shade(Shade::Muted)
                                .show(ui);
                            // A dimensional row deletes its constraint (#2579).
                            // Its accessible name says which row's it is.
                            let button = Button::new(crate::tl!("Delete"))
                                .size(craft::theme::ControlSize::Sm)
                                .show(ui)
                                .response
                                .accessible_name(format!("{} {}", crate::tl!("Delete"), r.name));
                            delete_held |= button.is_pointer_button_down_on();
                            if button.clicked() {
                                delete = Some(match r.constraint {
                                    Some(id) => ("delconstraint", json!({ "ids": [id] })),
                                    None => ("parameters", json!({ "delete": r.name })),
                                });
                            }
                            ui.end_row();
                        }
                    }
                });
            });
        },
    );
    ctx.data_mut(|d| {
        d.insert_temp(filter_id, filter);
        if let Some(r) = renaming {
            d.insert_temp(rename_id, (drawing, r));
        } else {
            d.remove::<(egui::Id, (String, String, bool))>(rename_id);
        }
    });
    let commands = [action, delete];
    if commands.iter().any(Option::is_some) {
        // Every refusal of this pass: an edit's is not lost to that of the Delete after it.
        let mut why = Vec::new();
        // Craft finishes the edit on pointer press, then Delete runs on release.
        // Keep both refusals from this click together, even across frames.
        if commands[1].is_some()
            && let Some(r) = refusal.filter(|r| r.delete_held)
        {
            why.push(r.why);
        }
        // The old and new name of a row renamed just now: a Delete clicked on it follows.
        let mut renamed: Option<(Value, Value)> = None;
        for (command, mut p) in commands.into_iter().flatten() {
            if let Some((old, new)) = &renamed
                && p.get("delete") == Some(old)
            {
                p = json!({ "delete": new });
            }
            let names = p.get("name").cloned().zip(p.get("rename").cloned());
            match app.run(command, p) {
                Ok(_) => renamed = names,
                Err(e) => why.push(e),
            }
        }
        let state_seen = app.session.state().map(|st| (st.uid, st.revision)).ok();
        ctx.data_mut(|d| {
            if why.is_empty() {
                d.remove::<Refusal>(refusal_id);
            } else {
                d.insert_temp(refusal_id, Refusal { state_seen, pass, why: why.join("; "), delete_held });
            }
        });
        // The refusal is drawn on the next frame, which nothing else may ask for.
        ctx.request_repaint();
    }
}

/// The in-place name editor: focused with the old name selected when it opens, so typing goes
/// here and not to the command line. `Some` when it closes: the new name on Enter, `""` otherwise.
fn rename_field(ui: &mut egui::Ui, id: egui::Id, old: &str, buf: &mut String, opening: bool) -> Option<String> {
    let mut field =
        TextField::new(crate::tl!("Name"), Bind::bound(buf)).id(id).edit_target(old).limit(None).width_chars(13).select_on_focus().submits();
    if opening {
        field = field.request_focus(FocusRequest::Take);
    }
    let resp = field.show(ui);
    // A held Delete button takes focus before the Enter that arrives on its release.
    let enter = resp.text_lost_focus && ui.input(|i| i.pointer.primary_released() && i.key_pressed(egui::Key::Enter));
    if resp.submitted || enter {
        Some(buf.trim().to_owned())
    } else if resp.escaped || crate::framework::field_escaped(ui.ctx(), id) || resp.text_lost_focus {
        Some(String::new())
    } else {
        None
    }
}

/// A text field committing on Enter / focus loss when changed.
///
/// `label` is the id of the visible label beside the field, so a screen reader reads the field as
/// that label instead of an unnamed text box.
pub fn expr_field(ui: &mut egui::Ui, id: egui::Id, value: &str, label: Option<egui::Id>) -> Option<String> {
    expr_commit(ui, id, value, label).filter(|t| !t.is_empty())
}

/// [`expr_field`] in a line of several, `width` points wide at most, where no label of its own
/// stands before it: `name` is what a screen reader calls it.
pub(crate) fn named_expr_field(ui: &mut egui::Ui, id: egui::Id, value: &str, name: &str, width: f32) -> Option<String> {
    named_expr_commit(ui, id, value, name, width).filter(|t| !t.is_empty())
}

/// [`named_expr_field`] that also commits an emptied field, as [`expr_commit`] does.
pub(crate) fn named_expr_commit(ui: &mut egui::Ui, id: egui::Id, value: &str, name: &str, width: f32) -> Option<String> {
    ui.scope(|ui| {
        ui.set_max_width(width);
        named_expression(ui, id, value, name, None)
    })
    .inner
}

/// [`expr_field`], also committing a field the user emptied (as `""`), for a caller that refuses
/// that entry and says why rather than quietly putting the value back.
pub fn expr_commit(ui: &mut egui::Ui, id: egui::Id, value: &str, label: Option<egui::Id>) -> Option<String> {
    named_expression(ui, id, value, crate::tl!("Value"), label)
}

// Parameter labels become an editor themselves on double-click. Keep the expression's
// name available while the corresponding label is absent from the accessibility tree.
fn named_expression(ui: &mut egui::Ui, id: egui::Id, value: &str, name: &str, label: Option<egui::Id>) -> Option<String> {
    edit_field(ui, id, value, name, label).events.committed().map(|text| text.trim()).filter(|text| *text != value).map(str::to_owned)
}

/// Quick Properties expression field: commits non-empty changed text and returns focus to the
/// drawing on every Enter, including unchanged or emptied input.
pub(crate) fn quick_expr_field(ui: &mut egui::Ui, id: egui::Id, value: &str, label: Option<egui::Id>) -> Option<String> {
    let resp = edit_field(ui, id, value, crate::tl!("Value"), label);
    if resp.submitted {
        crate::framework::return_focus_to_drawing(ui.ctx());
    }
    resp.events.committed().map(|text| text.trim()).filter(|text| !text.is_empty() && *text != value).map(str::to_owned)
}

/// Quick Properties preserves spaces in drawing text and allows an empty dimension override,
/// returning focus to the drawing on every Enter.
pub(crate) fn text_commit(ui: &mut egui::Ui, id: egui::Id, value: &str, label: Option<egui::Id>) -> Option<String> {
    let resp = edit_field(ui, id, value, crate::tl!("Value"), label);
    if resp.submitted {
        crate::framework::return_focus_to_drawing(ui.ctx());
    }
    resp.events.committed().filter(|text| *text != value).cloned()
}

fn edit_field(ui: &mut egui::Ui, id: egui::Id, value: &str, name: &str, label: Option<egui::Id>) -> craft::ui::contract::EditResponse<String> {
    let typed = ui.data(|d| d.get_temp::<String>(id));
    let was_typed = typed.is_some();
    let mut buf = typed.unwrap_or_else(|| value.to_string());
    let resp = expression_editor(ui, id, name, label, &mut buf);
    if editing(ui, id, &resp) {
        // Until something is typed the field follows `value`, or leaving it would write back what an
        // undo had changed.
        if was_typed || resp.events.value().is_some() {
            ui.data_mut(|d| d.insert_temp(id, buf));
        }
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    // Only a commit from this field can change a drawing. A pending value
    // left over from a different document is not an edit.
    resp
}

fn expression_editor(
    ui: &mut egui::Ui,
    id: egui::Id,
    name: &str,
    label: Option<egui::Id>,
    buf: &mut String,
) -> craft::ui::contract::EditResponse<String> {
    let resp = TextField::new(name.to_owned(), Bind::bound(buf)).id(id.with("te")).limit(None).width_chars(17).submits().show(ui);
    if let Some(label) = label {
        resp.response.clone().labelled_by(label);
    }
    resp
}

fn editing(ui: &egui::Ui, id: egui::Id, resp: &craft::ui::contract::EditResponse<String>) -> bool {
    !resp.submitted && !resp.escaped && crate::framework::text_field_active(ui.ctx(), id.with("te"))
}

/// A docked editor owns its draft even when the panel is hidden.
pub(crate) fn retained_expr_commit(
    ui: &mut egui::Ui,
    id: egui::Id,
    value: &str,
    label: Option<egui::Id>,
    buffer: &mut Option<String>,
) -> Option<String> {
    let pending = buffer.is_some();
    let mut buf = buffer.take().unwrap_or_else(|| value.to_owned());
    let resp = expression_editor(ui, id, crate::tl!("Value"), label, &mut buf);
    if editing(ui, id, &resp) {
        *buffer = (buf != value).then_some(buf);
        return None;
    }
    // The field can lose focus while its panel is hidden.
    (!resp.escaped && (pending || resp.events.committed().is_some()) && buf.trim() != value).then(|| buf.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_intersection() {
        let p = intersect((Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)), (Vec2::new(5.0, -1.0), Vec2::new(5.0, 3.0)));
        assert!(p.is_some_and(|p| (p.x - 5.0).abs() < 1e-9 && p.y.abs() < 1e-9));
        assert!(intersect((Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)), (Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0))).is_none());
    }

    #[test]
    fn number_trimming() {
        assert_eq!(trim_num(12.5, 4), "12.5");
        assert_eq!(trim_num(45.0, 2), "45");
    }

    fn frame(ctx: &egui::Context, focused: bool, events: Vec<egui::Event>) -> Option<String> {
        let mut out = None;
        let input = egui::RawInput { focused, events, ..Default::default() };
        ctx.run_ui(input, |ui| out = expr_field(ui, egui::Id::unique("e"), "1", None)).drop_without_applying_deltas();
        out
    }

    #[test]
    fn pending_expression_survives_window_blur() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let id = egui::Id::unique("e");
        frame(&ctx, true, vec![]);
        use craft::ui::runtime::focus::{self, FocusTarget};
        assert!(focus::request(&ctx, FocusTarget::Id(id.with("te"))));
        assert_eq!(frame(&ctx, true, vec![egui::Event::Text("+2".into())]), None);
        assert_eq!(ctx.data_mut(|d| d.get_temp::<String>(id)).as_deref(), Some("1+2"));
        assert_eq!(frame(&ctx, false, vec![egui::Event::WindowFocused(false)]), None);
        assert_eq!(frame(&ctx, true, vec![egui::Event::WindowFocused(true)]), None);
        assert_eq!(ctx.data_mut(|d| d.get_temp::<String>(id)).as_deref(), Some("1+2"));
        let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        assert_eq!(frame(&ctx, true, vec![enter]).as_deref(), Some("1+2"));
    }
}
