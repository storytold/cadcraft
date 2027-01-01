//! Grip editing: dragging an object's grips (the points from [`EntityKind::grips`]) the way
//! AutoCAD does, plus the multi-functional grip modes (move, rotate, scale, mirror about a grip).
//!
//! The UI calls [`Session::grip_edit`]; every edit runs through a `grip.*` command so it is
//! undoable and reachable from scripts, the control channel and MCP.

use cadcraft_doc::{DimKind, Drawing, Entity, EntityKind, Handle, LwPolyline};
use cadcraft_geom::{Arc, EPS, Mat3, Polyline, Vec2, Vec3, norm_angle};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{EngineError, Result, Session};

/// What dragging a hot grip does (AutoCAD's grip modes, cycled with Space/Enter).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GripMode {
    /// Move the grip itself (the object's shape changes).
    #[default]
    Stretch,
    /// Move the whole object by the grip displacement.
    Move,
    /// Rotate the object about the grip; the angle is from the grip to the new point.
    Rotate,
    /// Scale the object about the grip; the factor is the distance from the grip to the new point.
    Scale,
    /// Mirror the object about the line from the grip to the new point.
    Mirror,
}

fn set_xy(p: &mut Vec3, q: Vec2) {
    p.x = q.x;
    p.y = q.y;
}

fn translated(k: &EntityKind, d: Vec2) -> EntityKind {
    let mut k = k.clone();
    k.transform(&Mat3::translate(d));
    k
}

/// What a polyline grip index refers to (matches the order of `EntityKind::grips`).
enum PolyGrip {
    Vertex(usize),
    /// Midpoint of the segment starting at this vertex.
    Mid(usize),
}

fn poly_grip(p: &LwPolyline, index: usize) -> Option<PolyGrip> {
    let n = p.vertices.len();
    // Start vertices of the non-degenerate segments, in the same order as Polyline::segments().
    let count = if p.closed { n } else { n.saturating_sub(1) };
    let mut seg_starts = Vec::with_capacity(count);
    for i in 0..count {
        let (Some(v), Some(w)) = (p.vertices.get(i), p.vertices.get((i + 1) % n.max(1))) else { continue };
        if v.p.near(w.p, EPS) && v.bulge.abs() < 1e-12 {
            continue;
        }
        seg_starts.push(i);
    }
    let mut k = 0usize;
    for i in 0..n {
        if k == index {
            return Some(PolyGrip::Vertex(i));
        }
        k += 1;
        if let Some(start) = seg_starts.get(i) {
            if k == index {
                return Some(PolyGrip::Mid(*start));
            }
            k += 1;
        }
    }
    None
}

/// The shape after dragging grip `index` to `to` (STRETCH mode). `None` when the grip does not
/// exist or the result would be degenerate.
pub fn stretch_grip(kind: &EntityKind, index: usize, to: Vec2) -> Option<EntityKind> {
    if !to.is_finite() {
        return None;
    }
    let grips = kind.grips();
    let from = *grips.get(index)?;
    let delta = to - from;
    if kind.is_picture() {
        return stretch_picture(kind, &grips, index, to);
    }
    let mut k = kind.clone();
    // The further parts of a broken table move on their own.
    if index > 0
        && let EntityKind::Table(t) = &mut k
        && let Some(b) = &mut t.breaks
    {
        let i = index - 1;
        if b.offsets.len() <= i {
            b.offsets.resize(i + 1, Vec2::ZERO);
        }
        if let Some(o) = b.offsets.get_mut(i) {
            *o += delta;
        }
        return Some(k);
    }
    match &mut k {
        EntityKind::Line(l) => match index {
            0 => set_xy(&mut l.a, to),
            1 => return Some(translated(kind, delta)),
            _ => set_xy(&mut l.b, to),
        },
        EntityKind::Point(_) | EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_) | EntityKind::Table(_) => {
            return Some(translated(kind, delta));
        }
        EntityKind::Hatch(_) | EntityKind::Tolerance(_) => return Some(translated(kind, delta)),
        EntityKind::Circle(c) => {
            if index == 0 {
                return Some(translated(kind, delta));
            }
            let r = c.center.xy().dist(to);
            if r <= EPS {
                return None;
            }
            c.radius = r;
        }
        EntityKind::Arc(a) => {
            return stretch_arc(kind, a, index, to, delta);
        }
        EntityKind::Ellipse(e) => {
            if e.major.xy().len() <= EPS {
                return None;
            }
            if index == 0 {
                return Some(translated(kind, delta));
            }
            stretch_ellipse(e, index, to)?;
        }
        EntityKind::LwPolyline(p) => {
            let before = p.clone();
            stretch_polyline(p, &before, index, to, delta)?;
        }
        EntityKind::Polyline3d(p) => set_xy(p.points.get_mut(index)?, to),
        EntityKind::Spline(sp) => {
            if sp.fit.is_empty() {
                // A closed spline's repeats of the control vertex move with it (#3566).
                let copies = sp.control_copies(index);
                if copies.is_empty() {
                    return None;
                }
                for i in copies {
                    *sp.control.get_mut(i)? = to;
                }
            } else {
                let mut fit = sp.fit.clone();
                *fit.get_mut(index)? = to;
                *sp = sp.refit(&fit, sp.closed);
            }
        }
        // Centre, base radius (and start angle), top radius.
        EntityKind::Helix(h) => match index {
            0 => return Some(translated(kind, delta)),
            1 => {
                let r = h.center.xy().dist(to);
                if r <= EPS {
                    return None;
                }
                h.base_radius = r;
                h.start_angle = h.center.xy().angle_to(to);
            }
            _ => h.top_radius = h.center.xy().dist(to),
        },
        EntityKind::Ray(r) | EntityKind::XLine(r) => {
            if index == 0 {
                return Some(translated(kind, delta));
            }
            let d = (to - r.base.xy()).normalized();
            let run = r.dir.xy().len();
            if d == Vec2::ZERO || run == 0.0 {
                return None;
            }
            // A direction grip turns the ray in plan, keeping its rise and run.
            r.dir = (d * run).to3(r.dir.z);
        }
        EntityKind::Insert(i) => {
            if index == 0 {
                return Some(translated(kind, delta));
            }
            let k = i.grip_attribs().nth(index - 1).map(|(k, _)| k)?;
            let a = i.attribs.get_mut(k)?;
            let ip = a.text.insert.xy() + delta;
            set_xy(&mut a.text.insert, ip);
            if let Some(al) = &mut a.text.align_pt {
                let q = al.xy() + delta;
                set_xy(al, q);
            }
            // A multiline attribute is drawn from its multiline text: it moves too.
            a.transform_multiline(&Mat3::translate(delta));
        }
        EntityKind::Dimension(d) => {
            match index {
                0 => set_xy(&mut d.p13, to),
                1 => set_xy(&mut d.p14, to),
                2 => {
                    set_xy(&mut d.defpt, to);
                    if matches!(d.kind, DimKind::Radius | DimKind::Diameter) {
                        d.user_text_pos = false;
                    }
                }
                _ => {
                    set_xy(&mut d.text_mid, to);
                    d.user_text_pos = true;
                }
            }
            d.block = None;
        }
        EntityKind::Leader(l) => set_xy(l.vertices.get_mut(index)?, to),
        EntityKind::MLine(m) => set_xy(&mut m.vertices.get_mut(index)?.p, to),
        EntityKind::MLeader(m) => {
            let mut idx = 0usize;
            let mut done = false;
            'outer: for l in &mut m.leaders {
                for v in l.iter_mut() {
                    if idx == index {
                        set_xy(v, to);
                        done = true;
                        break 'outer;
                    }
                    idx += 1;
                }
            }
            if !done {
                // The landing grip moves the landing and its content.
                let ld = m.landing.xy() + delta;
                set_xy(&mut m.landing, ld);
                if let Some(t) = &mut m.text {
                    let q = t.insert.xy() + delta;
                    set_xy(&mut t.insert, q);
                }
                if let Some(b) = &mut m.block {
                    let q = b.insert.xy() + delta;
                    set_xy(&mut b.insert, q);
                }
            }
        }
        EntityKind::Solid(s) | EntityKind::Trace(s) => set_xy(s.corners.get_mut(index)?, to),
        EntityKind::Face3d(f) => set_xy(f.corners.get_mut(index)?, to),
        EntityKind::PolyfaceMesh(m) => set_xy(m.vertices.get_mut(index)?, to),
        EntityKind::Region(_) => return Some(translated(kind, delta)),
        EntityKind::Viewport(v) => {
            let opposite = *grips.get((index + 2) % 4)?;
            let w = (to.x - opposite.x).abs();
            let h = (to.y - opposite.y).abs();
            if w <= EPS || h <= EPS {
                return None;
            }
            let c = to.mid(opposite);
            set_xy(&mut v.center, c);
            v.width = w;
            v.height = h;
        }
        EntityKind::Wipeout(w) => w.set_vertex(index, to)?,
        // Pictures were handled above.
        EntityKind::Image(_) | EntityKind::Unknown(_) => return None,
    }
    Some(k)
}

/// A picture's corner grip resizes it in proportion, the opposite corner staying where it is; its centre
/// grip moves it. `None` when the corner is dragged to or past the opposite one.
fn stretch_picture(kind: &EntityKind, grips: &[Vec2], index: usize, to: Vec2) -> Option<EntityKind> {
    let from = *grips.get(index)?;
    if index == 4 {
        return Some(translated(kind, to - from));
    }
    let opposite = *grips.get((index + 2) % 4)?;
    let diagonal = from - opposite;
    let long = diagonal.dot(diagonal);
    if long <= EPS * EPS {
        return None;
    }
    // How far along the diagonal the grip is dragged, as a multiple of the diagonal.
    let s = (to - opposite).dot(diagonal) / long;
    if !s.is_finite() || s <= 1e-6 {
        return None;
    }
    let mut k = kind.clone();
    k.transform(&Mat3::scale_about(opposite, s));
    Some(k)
}

fn stretch_arc(kind: &EntityKind, arc: &cadcraft_doc::Arc, index: usize, to: Vec2, delta: Vec2) -> Option<EntityKind> {
    let geometry = Arc::new(arc.center.xy(), arc.radius, arc.start, arc.end);
    let (mut start, mut mid, mut end) = (geometry.start_point(), geometry.mid_point(), geometry.end_point());
    match index {
        0 => start = to,
        1 => mid = to,
        2 => end = to,
        _ => return Some(translated(kind, delta)),
    }
    let adjusted = Arc::from_3_points(start, mid, end)?;
    Some(crate::cmd::helpers::arc(&adjusted))
}

fn stretch_ellipse(ellipse: &mut cadcraft_doc::Ellipse, index: usize, to: Vec2) -> Option<()> {
    let center = ellipse.center.xy();
    let major = ellipse.major.xy();
    let major_len = major.len();
    if major_len <= EPS {
        return None;
    }
    let minor_len = major_len * ellipse.ratio;
    match index {
        1 | 3 => stretch_ellipse_major(ellipse, index, to, center, minor_len)?,
        _ => stretch_ellipse_minor(ellipse, to, center, major, major_len)?,
    }
    Some(())
}

fn stretch_ellipse_major(ellipse: &mut cadcraft_doc::Ellipse, index: usize, to: Vec2, center: Vec2, minor_len: f64) -> Option<()> {
    let axis = if index == 1 { to - center } else { center - to };
    let len = axis.len();
    if len <= EPS {
        return None;
    }
    if len >= minor_len {
        ellipse.major = axis.to3(0.0);
        ellipse.ratio = (minor_len / len).clamp(1e-9, 1.0);
    } else {
        ellipse.major = (axis.normalized().perp() * minor_len).to3(0.0);
        ellipse.ratio = (len / minor_len).clamp(1e-9, 1.0);
        shift_params(ellipse, -std::f64::consts::FRAC_PI_2);
    }
    Some(())
}

fn stretch_ellipse_minor(ellipse: &mut cadcraft_doc::Ellipse, to: Vec2, center: Vec2, major: Vec2, major_len: f64) -> Option<()> {
    let unit = major / major_len;
    let minor_len = (to - center).dot(unit.perp()).abs();
    if minor_len <= EPS {
        return None;
    }
    if minor_len <= major_len {
        ellipse.ratio = (minor_len / major_len).clamp(1e-9, 1.0);
    } else {
        ellipse.major = (unit.perp() * minor_len).to3(0.0);
        ellipse.ratio = (major_len / minor_len).clamp(1e-9, 1.0);
        shift_params(ellipse, -std::f64::consts::FRAC_PI_2);
    }
    Some(())
}

/// Drag grip `index` of `before` to `to`, `delta` from where it was, and leave the result in `polyline`: the same
/// polyline, or `before` with other grips dragged already. The vertices the grip takes along are looked up in `before`
/// and moved from where they were there, so a segment that lost its length on the way changes nothing.
fn stretch_polyline(polyline: &mut LwPolyline, before: &LwPolyline, index: usize, to: Vec2, delta: Vec2) -> Option<()> {
    let count = before.vertices.len();
    match poly_grip(before, index)? {
        PolyGrip::Vertex(i) => polyline.vertices.get_mut(i)?.p = to,
        PolyGrip::Mid(i) => {
            let next = (i + 1) % count.max(1);
            if before.vertices.get(i)?.bulge.abs() > 1e-12 {
                // Arc segment: reshape through the dragged midpoint.
                let (start, end) = (polyline.vertices.get(i)?.p, polyline.vertices.get(next)?.p);
                polyline.vertices.get_mut(i)?.bulge = crate::cmd::curves::bulge_through(start, to, end);
            } else {
                let (start, end) = (before.vertices.get(i)?.p, before.vertices.get(next)?.p);
                polyline.vertices.get_mut(i)?.p = start + delta;
                polyline.vertices.get_mut(next)?.p = end + delta;
            }
        }
    }
    Some(())
}

/// [`stretch_shown`] without multileader landing orientation, for one of several grips dragged
/// together: `cur` is `before` with some of them dragged already, and `index` counts the grips of
/// `before`. A polyline's grips are numbered anew when a segment of it loses its length; a
/// multileader's landing is oriented once all of its moved grips are in place
/// ([`orient_shown_mleader`]).
pub(crate) fn stretch_next(d: &Drawing, before: &Entity, cur: &Entity, index: usize, to: Vec2, view: Option<f64>) -> Option<Entity> {
    let (EntityKind::LwPolyline(old), EntityKind::LwPolyline(p)) = (&before.kind, &cur.kind) else {
        return stretch_shown_raw(d, cur, index, to, view);
    };
    if !to.is_finite() {
        return None;
    }
    let mut p = p.clone();
    stretch_polyline(&mut p, old, index, to, to - *before.kind.grips().get(index)?)?;
    Some(Entity { kind: EntityKind::LwPolyline(p), ..cur.clone() })
}

/// Where grip `index` of `before` is in `after`, the same object with some of its grips dragged.
pub(crate) fn grip_after(d: &Drawing, before: &Entity, after: &Entity, index: usize, view: Option<f64>) -> Option<Vec2> {
    let (EntityKind::LwPolyline(old), EntityKind::LwPolyline(p)) = (&before.kind, &after.kind) else {
        return shown_grips(d, after, view).get(index).copied();
    };
    match poly_grip(old, index)? {
        PolyGrip::Vertex(i) => p.vertices.get(i).map(|v| v.p),
        PolyGrip::Mid(i) => {
            let (start, end) = (*p.vertices.get(i)?, *p.vertices.get((i + 1) % p.vertices.len().max(1))?);
            // A segment without length has no middle but its ends.
            let segment = Polyline { vertices: vec![start, end], closed: false }.segments();
            Some(segment.first().map_or(start.p, |s| s.mid()))
        }
    }
}

/// How many grips of `p` go along with grip `index`, itself included: a straight segment's middle takes both ends, a
/// vertex only itself. 0 for an arc segment's middle, which shapes the arc between its ends and so comes after them.
pub(crate) fn polyline_reach(p: &LwPolyline, index: usize) -> usize {
    match poly_grip(p, index) {
        Some(PolyGrip::Vertex(_)) => 1,
        Some(PolyGrip::Mid(i)) if p.vertices.get(i).is_some_and(|v| v.bulge.abs() <= 1e-12) => 3,
        _ => 0,
    }
}

fn shift_params(e: &mut cadcraft_doc::Ellipse, by: f64) {
    let full = (cadcraft_geom::ccw_sweep(e.start, e.end) - cadcraft_geom::TAU).abs() < 1e-9;
    if !full {
        e.start = norm_angle(e.start + by);
        e.end = norm_angle(e.end + by);
    }
}

/// A multifunctional grip option besides Stretch (the menu a polyline, line or arc grip shows).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GripAction {
    /// Polyline: insert a vertex after this vertex, or on this segment.
    AddVertex,
    /// Polyline: remove this vertex.
    RemoveVertex,
    /// Polyline: make this straight segment an arc through a picked point.
    ToArc,
    /// Polyline: make this arc segment straight.
    ToLine,
    /// Line or arc end: lengthen or shorten the object along itself.
    Lengthen,
    /// Arc midpoint: change the radius, keeping the center and angles.
    Radius,
}

impl GripAction {
    /// The command-line keyword at the hot-grip prompt.
    pub fn keyword(self) -> &'static str {
        match self {
            GripAction::AddVertex => "Add vertex",
            GripAction::RemoveVertex => "Remove vertex",
            GripAction::ToArc => "conVert to arc",
            GripAction::ToLine => "conVert to line",
            GripAction::Lengthen => "Lengthen",
            GripAction::Radius => "Radius",
        }
    }
    /// The grip menu label.
    pub fn label(self) -> &'static str {
        match self {
            GripAction::AddVertex => "Add Vertex",
            GripAction::RemoveVertex => "Remove Vertex",
            GripAction::ToArc => "Convert to Arc",
            GripAction::ToLine => "Convert to Line",
            GripAction::Lengthen => "Lengthen",
            GripAction::Radius => "Radius",
        }
    }
    /// The mode name on the command line ("** ADD VERTEX **").
    pub fn title(self) -> &'static str {
        match self {
            GripAction::AddVertex => "** ADD VERTEX **",
            GripAction::RemoveVertex => "** REMOVE VERTEX **",
            GripAction::ToArc => "** CONVERT TO ARC **",
            GripAction::ToLine => "** CONVERT TO LINE **",
            GripAction::Lengthen => "** LENGTHEN **",
            GripAction::Radius => "** RADIUS **",
        }
    }
    /// Whether the option needs a point (or value); the others act at once.
    pub fn needs_point(self) -> bool {
        !matches!(self, GripAction::RemoveVertex | GripAction::ToLine)
    }
}

/// The multifunctional options of grip `index` of `kind` (empty when it has only Stretch):
/// polyline vertices Add/Remove Vertex, polyline segment midpoints Add Vertex and Convert to
/// Arc/Line, line and arc ends Lengthen, the arc midpoint Radius.
pub fn grip_actions(kind: &EntityKind, index: usize) -> Vec<GripAction> {
    match kind {
        EntityKind::LwPolyline(p) => match poly_grip(p, index) {
            Some(PolyGrip::Vertex(_)) if p.vertices.len() > 2 => vec![GripAction::AddVertex, GripAction::RemoveVertex],
            Some(PolyGrip::Vertex(_)) => vec![GripAction::AddVertex],
            Some(PolyGrip::Mid(i)) => {
                let arc = p.vertices.get(i).is_some_and(|v| v.bulge.abs() > 1e-12);
                vec![GripAction::AddVertex, if arc { GripAction::ToLine } else { GripAction::ToArc }]
            }
            None => Vec::new(),
        },
        EntityKind::Line(_) if index == 0 || index == 2 => vec![GripAction::Lengthen],
        EntityKind::Arc(_) if index == 0 || index == 2 => vec![GripAction::Lengthen],
        EntityKind::Arc(_) if index == 1 => vec![GripAction::Radius],
        _ => Vec::new(),
    }
}

/// What to do instead when [`grip_action`] refuses, where there is something better to say than
/// that the option doesn't work: a point given to Lengthen on a vertical line.
pub(crate) fn grip_action_hint(kind: &EntityKind, index: usize, action: GripAction, to: Option<Vec2>, value: Option<f64>) -> Option<&'static str> {
    use crate::cmd::curves::{LineRun, VERTICAL_LINE};
    match (kind, action, to, value) {
        (EntityKind::Line(l), GripAction::Lengthen, Some(p), None) if p.is_finite() && grip_actions(kind, index).contains(&action) => {
            LineRun::new(l.a, l.b)?.len_to(p).is_none().then_some(VERTICAL_LINE)
        }
        _ => None,
    }
}

/// The object after the multifunctional `action` on grip `index`, with the picked point `to`
/// (Add Vertex: the new vertex; Convert to Arc: a point on the arc; Lengthen: the new end,
/// projected onto the object; Radius: a point on the new circle) or the typed `value` (Lengthen:
/// the change in length; Radius: the new radius). `None` when the option doesn't apply or the
/// result would be degenerate.
pub fn grip_action(kind: &EntityKind, index: usize, action: GripAction, to: Option<Vec2>, value: Option<f64>) -> Option<EntityKind> {
    if !grip_actions(kind, index).contains(&action) || to.is_some_and(|p| !p.is_finite()) || value.is_some_and(|v| !v.is_finite()) {
        return None;
    }
    let mut k = kind.clone();
    match (&mut k, action) {
        (EntityKind::LwPolyline(p), GripAction::AddVertex) => {
            let to = to?;
            let at = match poly_grip(p, index)? {
                PolyGrip::Vertex(i) | PolyGrip::Mid(i) => i,
            };
            if at >= p.vertices.len() {
                return None;
            }
            let v = p.vertices.get_mut(at)?;
            // The segment is split in two straight ones.
            v.bulge = 0.0;
            let nv = cadcraft_geom::PolyVertex { p: to, bulge: 0.0, ..*v };
            p.vertices.insert(at + 1, nv);
        }
        (EntityKind::LwPolyline(p), GripAction::RemoveVertex) => {
            let PolyGrip::Vertex(i) = poly_grip(p, index)? else { return None };
            if p.vertices.len() <= 2 || i >= p.vertices.len() {
                return None;
            }
            p.vertices.remove(i);
            // The segment into the removed vertex now runs to the next one: straight.
            let n = p.vertices.len();
            let prev = if i == 0 { if p.closed { n - 1 } else { return Some(k) } } else { i - 1 };
            p.vertices.get_mut(prev)?.bulge = 0.0;
        }
        (EntityKind::LwPolyline(p), GripAction::ToArc) => {
            let PolyGrip::Mid(i) = poly_grip(p, index)? else { return None };
            let j = (i + 1) % p.vertices.len().max(1);
            let (a, b) = (p.vertices.get(i)?.p, p.vertices.get(j)?.p);
            let bulge = crate::cmd::curves::bulge_through(a, to?, b);
            if bulge.abs() < 1e-12 || !bulge.is_finite() {
                return None;
            }
            p.vertices.get_mut(i)?.bulge = bulge;
        }
        (EntityKind::LwPolyline(p), GripAction::ToLine) => {
            let PolyGrip::Mid(i) = poly_grip(p, index)? else { return None };
            p.vertices.get_mut(i)?.bulge = 0.0;
        }
        (EntityKind::Line(l), GripAction::Lengthen) => {
            let (fixed, end) = if index == 0 { (l.b, l.a) } else { (l.a, l.b) };
            let run = crate::cmd::curves::LineRun::new(fixed, end)?;
            let new_len = match (value, to) {
                (Some(d), _) => run.len + d,
                (None, Some(p)) => run.len_to(p)?,
                _ => return None,
            };
            if !(new_len > EPS && new_len.is_finite()) {
                return None;
            }
            *(if index == 0 { &mut l.a } else { &mut l.b }) = run.end_at(new_len)?;
        }
        (EntityKind::Arc(a), GripAction::Lengthen) => {
            let c = a.center.xy();
            let ang = match (value, to) {
                (Some(d), _) if a.radius > EPS => {
                    let da = d / a.radius;
                    if index == 0 { a.start - da } else { a.end + da }
                }
                (None, Some(p)) if !p.near(c, EPS) => c.angle_to(p),
                _ => return None,
            };
            let ang = norm_angle(ang);
            if index == 0 {
                a.start = ang;
            } else {
                a.end = ang;
            }
            let sweep = cadcraft_geom::ccw_sweep(a.start, a.end);
            if !(sweep > 1e-9 && sweep < cadcraft_geom::TAU - 1e-9) {
                return None;
            }
        }
        (EntityKind::Arc(a), GripAction::Radius) => {
            let r = match (value, to) {
                (Some(r), _) => r,
                (None, Some(p)) => a.center.xy().dist(p),
                _ => return None,
            };
            if !(r > EPS && r.is_finite()) {
                return None;
            }
            a.radius = r;
        }
        _ => return None,
    }
    Some(k)
}

/// The transform for a multi-functional grip mode about `base` with the dragged point `to`.
pub fn mode_matrix(mode: GripMode, base: Vec2, to: Vec2) -> Option<Mat3> {
    match mode {
        GripMode::Stretch => None,
        GripMode::Move => Some(Mat3::translate(to - base)),
        GripMode::Rotate => Some(Mat3::rotate_about(base, base.angle_to(to))),
        GripMode::Scale => {
            let f = base.dist(to);
            (f > EPS && f.is_finite()).then(|| Mat3::scale_about(base, f))
        }
        GripMode::Mirror => (!base.near(to, EPS)).then(|| Mat3::mirror(base, to)),
    }
}

impl Session {
    /// Drag grip `grip_index` of `handle` to `new_point` in `mode` (one undo step).
    /// The base point of the rotate/scale/mirror modes is the grip itself. As in AutoCAD the edit
    /// covers the selection: a stretch drags the grips of other selected objects that sit on the
    /// same point, and the other modes transform every selected object.
    pub fn grip_edit(&mut self, handle: Handle, grip_index: usize, new_point: Vec2, mode: GripMode) -> Result<()> {
        let to = [new_point.x, new_point.y];
        let hs: Vec<String> = std::iter::once(handle).chain(self.selection().into_iter().filter(|h| *h != handle)).map(|h| h.hex()).collect();
        let r = match mode {
            GripMode::Stretch => self.execute("grip.move", &json!({ "handle": handle.hex(), "handles": hs, "index": grip_index, "to": to })),
            GripMode::Move => {
                self.execute("grip.move", &json!({ "handles": hs, "baseHandle": handle.hex(), "index": grip_index, "to": to, "mode": "move" }))
            }
            GripMode::Rotate => self.execute("grip.rotate", &json!({ "handles": hs, "baseHandle": handle.hex(), "index": grip_index, "to": to })),
            GripMode::Scale => self.execute("grip.scale", &json!({ "handles": hs, "baseHandle": handle.hex(), "index": grip_index, "to": to })),
            GripMode::Mirror => self.execute("grip.mirror", &json!({ "handles": hs, "baseHandle": handle.hex(), "index": grip_index, "to": to })),
        };
        r.map(|_| ())
    }

    /// Grip points of an object (the indices `grip_edit` takes).
    pub fn grips_of(&self, handle: Handle) -> Result<Vec<Vec2>> {
        let d = self.doc()?;
        d.entity(handle).map(|e| shown_grips(d, e, self.anno_view())).ok_or_else(|| EngineError::Other("no such object".into()))
    }
}

/// The grip points of `e` as it shows (the indices `grip_edit` takes): an annotative object's at
/// the annotation scale it shows at and its position there. `view`: the active viewport's scale
/// in MSPACE ([`crate::DocState::anno_view`]), else the current annotation scale applies.
pub fn shown_grips(d: &Drawing, e: &Entity, view: Option<f64>) -> Vec<Vec2> {
    let mut g = d.anno_shown_in(e, view).grips();
    // A clipped reference's boundary vertices follow its own grips.
    g.extend(clip::vertex_grips(d, e));
    g
}

/// The grips of [`shown_grips`] without a clipped reference's boundary vertices: the ones another
/// object's grip drags along when they sit on the same point (connected objects stay connected).
/// A boundary vertex is only edited when it is itself the grip dragged, never by sharing a point
/// with another object's grip. The indices are those of [`shown_grips`].
pub fn shown_own_grips(d: &Drawing, e: &Entity, view: Option<f64>) -> Vec<Vec2> {
    d.anno_shown_in(e, view).grips()
}

/// The world-X side of a text multileader's visible words that all leader endpoints lie on:
/// `Some(1.0)` when every leader ends strictly west of the midpoint, `Some(-1.0)` when every
/// leader ends strictly east, or `None` when leaders straddle or touch the midpoint.
fn leader_side_for_mid(leaders: &[Vec<cadcraft_geom::Vec3>], mid_x: f64) -> Option<f64> {
    if !mid_x.is_finite() {
        return None;
    }
    let (mut all_left, mut all_right, mut any) = (true, true, false);
    for pt in leaders.iter().filter_map(|l| l.last()) {
        any = true;
        if pt.x >= mid_x - 1e-9 {
            all_left = false;
        }
        if pt.x <= mid_x + 1e-9 {
            all_right = false;
        }
    }
    if !any || all_left == all_right {
        return None;
    }
    Some(if all_left { 1.0 } else { -1.0 })
}

fn mleader_leader_side(d: &Drawing, kind: &EntityKind) -> Option<f64> {
    let EntityKind::MLeader(m) = kind else { return None };
    if m.block.is_some() || m.leaders.is_empty() {
        return None;
    }
    let t = m.text.as_ref()?;
    let (min_x, max_x) = cadcraft_render::mtext_visible_x_span(d, t).unwrap_or((t.insert.x, t.insert.x));
    leader_side_for_mid(&m.leaders, (min_x + max_x) * 0.5)
}

/// Compute the flipped landing position relative to the rotated text's `near_end` and `far_end`,
/// preserving either an axial offset (when the landing lies along `axis`) or a horizontal offset
/// matching `draw_mleader`'s horizontal dogleg.
fn flipped_mleader_landing(
    land: Vec2,
    axis: Vec2,
    (near_end, far_end): (Vec2, Vec2),
    (cur_dir, want_dir): (f64, f64),
    fallback_offset: f64,
) -> Option<Vec2> {
    let to_land = land - near_end;
    let out = if to_land.len() <= 1e-12 {
        far_end
    } else if to_land.cross(axis).abs() <= 1e-6 * (1.0 + to_land.len()) {
        let axis_sign = if axis.x >= 0.0 { 1.0 } else { -1.0 };
        let raw_offset = (near_end - land).dot(axis) * cur_dir * axis_sign;
        let offset = if raw_offset.is_finite() && raw_offset >= 0.0 { raw_offset } else { fallback_offset };
        if !offset.is_finite() {
            return None;
        }
        far_end - axis * (want_dir * axis_sign * offset)
    } else {
        let raw_offset = (near_end.x - land.x) * cur_dir;
        let offset = if raw_offset.is_finite() && raw_offset >= 0.0 { raw_offset } else { fallback_offset };
        if !offset.is_finite() {
            return None;
        }
        let dy = if raw_offset.is_finite() && raw_offset >= 0.0 { to_land.y } else { 0.0 };
        far_end + Vec2::new(-want_dir * offset, dy)
    };
    out.is_finite().then_some(out)
}

/// Put a text multileader's landing on the world-X side of its visible text that faces the leader
/// when a stretch moves the leaders onto the opposite side of the visible text's world-X midpoint:
/// move the landing across the visible text, keep the visible words in place, and flip left/right
/// attachment to match (#5398).
fn orient_mleader_landing(d: &Drawing, before_kind: &EntityKind, kind: &mut EntityKind, scale: f64) -> bool {
    let EntityKind::MLeader(m) = kind else { return false };
    if m.block.is_some() || m.leaders.is_empty() {
        return false;
    }
    let Some(t) = &mut m.text else { return false };
    let rot = if t.rotation.is_finite() { t.rotation } else { 0.0 };
    let axis = Vec2::from_angle(rot);
    if !axis.is_finite() {
        return false;
    }
    let (span_u, min_x, max_x) = if axis.x.abs() <= 1e-6 {
        let (lx, rx) = cadcraft_render::mtext_visible_x_span(d, t).unwrap_or((t.insert.x, t.insert.x));
        (None, lx, rx)
    } else {
        let (u0, u1) = cadcraft_render::mtext_content_span_entity(d, t).unwrap_or((0.0, 0.0));
        let (ax, bx) = (t.insert.x + axis.x * u0, t.insert.x + axis.x * u1);
        (Some((u0, u1)), ax.min(bx), ax.max(bx))
    };
    if !(min_x.is_finite() && max_x.is_finite()) {
        return false;
    }
    let mid_x = (min_x + max_x) * 0.5;
    let Some(want_dir) = leader_side_for_mid(&m.leaders, mid_x) else { return false };
    let attach = t.attach.clamp(1, 9);
    let col = (attach - 1) % 3;
    let land = m.landing.xy();
    // Check the visible text's world-X midpoint before `t.insert`, since explicit paragraph
    // alignment inside a wide wrap box can leave `t.insert` on the far side of the landing.
    let mid_dx = mid_x - land.x;
    let ins_dx = t.insert.x - land.x;
    let left_of_landing = if mid_dx.abs() > 1e-12 {
        mid_dx < 0.0
    } else if ins_dx.abs() > 1e-12 {
        ins_dx < 0.0
    } else {
        col == 2
    };
    let cur_dir = if left_of_landing { -1.0 } else { 1.0 };
    // Fast check before laying out `before_kind`: uncrossed drags stop after a single layout.
    if cur_dir == want_dir || mleader_leader_side(d, before_kind) == Some(want_dir) {
        return false;
    }
    let style_gap =
        d.mleader_styles.iter().find(|s| s.name.eq_ignore_ascii_case(&m.style)).or(d.mleader_styles.first()).map_or(0.09, |s| s.landing_gap.max(0.0));
    let fallback_offset = m.dogleg.max(0.0) + style_gap * scale;
    let Some((u0, u1)) = span_u else {
        // Near-vertical text: flip the landing horizontally across the visible world-X bounds,
        // keeping `t.attach` and `m.landing.y` unchanged.
        let raw_offset = if cur_dir > 0.0 { min_x - land.x } else { land.x - max_x };
        let offset = if raw_offset.is_finite() && raw_offset >= 0.0 { raw_offset } else { fallback_offset };
        let new_x = if want_dir > 0.0 { min_x - offset } else { max_x + offset };
        if !(offset.is_finite() && new_x.is_finite()) {
            return false;
        }
        m.landing.x = new_x;
        return true;
    };
    let (west_u, east_u, west_col) = if axis.x >= 0.0 { (u0, u1, 0u8) } else { (u1, u0, 2u8) };
    let east_col = 2 - west_col;
    let west_end = t.insert.xy() + axis * west_u;
    let east_end = t.insert.xy() + axis * east_u;
    let near_end = if cur_dir > 0.0 { west_end } else { east_end };
    let far_end = if want_dir > 0.0 { west_end } else { east_end };
    let want_col = if want_dir > 0.0 { west_col } else { east_col };
    let Some(new_landing) = flipped_mleader_landing(land, axis, (near_end, far_end), (cur_dir, want_dir), fallback_offset) else {
        return false;
    };
    if col != want_col && (col == 0 || col == 2) {
        t.attach = (attach - 1) / 3 * 3 + want_col + 1;
        let (new_u0, _) = cadcraft_render::mtext_content_span_entity(d, t).unwrap_or((0.0, 0.0));
        let shift = axis * (u0 - new_u0);
        if !shift.is_finite() {
            return false;
        }
        t.insert.x += shift.x;
        t.insert.y += shift.y;
    }
    set_xy(&mut m.landing, new_landing);
    true
}

/// The grip index of a multileader's landing point in [`shown_grips`].
pub(crate) fn mleader_landing_grip(kind: &EntityKind) -> Option<usize> {
    let EntityKind::MLeader(m) = kind else { return None };
    Some(m.leaders.iter().map(Vec::len).sum())
}

/// Orient a plain or single-scale annotative multileader's landing to face its leaders at the
/// displayed scale when the stretch changed which side of the text the leaders end on.
/// Multi-scale annotative multileaders share one landing and attachment across scales of different
/// text widths and per-scale offsets, so their landing side stays untouched. Returns `true` if
/// the landing flipped.
pub(crate) fn orient_shown_mleader(d: &Drawing, before: &Entity, e: &mut Entity, view: Option<f64>) -> bool {
    if !matches!(e.kind, EntityKind::MLeader(_)) || !matches!(before.kind, EntityKind::MLeader(_)) || e.common.anno_scales.len() > 1 {
        return false;
    }
    let (Some(_), cadcraft_doc::AnnoDraw::Scaled { factor, by }) = (d.anno_shown_scale_in(e, view), d.anno_draw_in(e, view)) else {
        return orient_mleader_landing(d, &before.kind, &mut e.kind, 1.0);
    };
    let before_shown = d.anno_placed(before, factor, by).kind;
    let shown = d.anno_placed(e, factor, by).kind;
    let mut k = shown.clone();
    if !orient_mleader_landing(d, &before_shown, &mut k, factor) {
        return false;
    }
    cadcraft_doc::shift_position(&mut k, -by);
    let mut back = cadcraft_doc::anno_scaled(&Entity { kind: k.clone(), ..e.clone() }, 1.0 / factor).kind;
    keep_unedited_heights(&mut back, &e.kind, &shown, &k);
    e.kind = back;
    true
}

/// `e` with grip `index` of [`shown_grips`] moved to `to`, or `None` when that grip can't move
/// there. An annotative object's position grip moves it at the scale it shows at only when it
/// supports several scales; its other grips change its shape at every scale (the edit is taken
/// back to paper size).
pub fn stretch_shown(d: &Drawing, e: &Entity, index: usize, to: Vec2, view: Option<f64>) -> Option<Entity> {
    let mut out = stretch_shown_raw(d, e, index, to, view)?;
    orient_shown_mleader(d, e, &mut out, view);
    Some(out)
}

pub(crate) fn stretch_shown_raw(d: &Drawing, e: &Entity, index: usize, to: Vec2, view: Option<f64>) -> Option<Entity> {
    let with = |kind: EntityKind| Some(Entity { kind, ..e.clone() });
    // A boundary grip of a clipped reference comes after the reference's own grips.
    if let Some(i) = index.checked_sub(e.kind.grips().len()).filter(|_| matches!(e.kind, EntityKind::Insert(_))) {
        return clip::stretch(d, e, &[(i, to)]);
    }
    let (Some(scale), cadcraft_doc::AnnoDraw::Scaled { factor, by }) = (d.anno_shown_scale_in(e, view), d.anno_draw_in(e, view)) else {
        return with(stretch_grip(&e.kind, index, to)?);
    };
    let shown = d.anno_placed(e, factor, by).kind;
    let from = *shown.grips().get(index)?;
    let delta = to - from;
    if !delta.is_finite() {
        return None;
    }
    if cadcraft_doc::is_position_grip(&e.kind, index) {
        if e.common.anno_scales.len() > 1 {
            let mut out = e.clone();
            out.common.move_at(&scale.name, delta);
            return Some(out);
        }
        let stored = *e.kind.grips().get(index)?;
        return with(stretch_grip(&e.kind, index, stored + delta)?);
    }
    // A shape grip: stretch the object as it shows, then take it back to paper size.
    let mut k = stretch_grip(&shown, index, to)?;
    cadcraft_doc::shift_position(&mut k, -by);
    let k = match (k, &e.kind) {
        (EntityKind::Dimension(mut dm), EntityKind::Dimension(old)) => {
            // A dimension's geometry isn't scaled: only its style scale was.
            dm.overrides = old.overrides.clone();
            if by != Vec2::ZERO {
                dm.user_text_pos = old.user_text_pos;
            }
            EntityKind::Dimension(dm)
        }
        (k, _) => {
            let mut back = cadcraft_doc::anno_scaled(&Entity { kind: k.clone(), ..e.clone() }, 1.0 / factor).kind;
            keep_unedited_heights(&mut back, &e.kind, &shown, &k);
            back
        }
    };
    with(k)
}

/// Heights the stretch left as they were take their stored value back when the object goes to
/// paper size. A multileader's text or a block attribute stored at 0 is drawn at its resolved
/// height ([`Drawing::text_height`], [`Drawing::mtext_height`]); that height scaled back to paper
/// would store a real height the user never set. Only a height the edit changed (`edited` differs
/// from `shown`) is written back from the resolved one. A TEXT or MTEXT has no height grip, so its
/// stretch never reaches this helper (`cadcraft_doc::is_position_grip`).
fn keep_unedited_heights(back: &mut EntityKind, stored: &EntityKind, shown: &EntityKind, edited: &EntityKind) {
    match (back, stored, shown, edited) {
        (EntityKind::MLeader(b), EntityKind::MLeader(s), EntityKind::MLeader(sh), EntityKind::MLeader(k)) => {
            if let (Some(bt), Some(st), Some(sht), Some(kt)) = (b.text.as_mut(), s.text.as_ref(), sh.text.as_ref(), k.text.as_ref())
                && kt.height == sht.height
            {
                bt.height = st.height;
            }
        }
        (EntityKind::Insert(b), EntityKind::Insert(s), EntityKind::Insert(sh), EntityKind::Insert(k)) => {
            for (i, ba) in b.attribs.iter_mut().enumerate() {
                let (Some(sa), Some(sha), Some(ka)) = (s.attribs.get(i), sh.attribs.get(i), k.attribs.get(i)) else {
                    continue;
                };
                if ka.text.height == sha.text.height {
                    ba.text.height = sa.text.height;
                }
                if let (Some(bm), Some(sm), Some(shm), Some(km)) =
                    (ba.multiline.as_mut(), sa.multiline.as_ref(), sha.multiline.as_ref(), ka.multiline.as_ref())
                    && km.mtext.height == shm.mtext.height
                {
                    bm.mtext.height = sm.mtext.height;
                }
            }
        }
        _ => {}
    }
}

/// Polyline helper kept public for the UI: segment midpoints are grips too.
pub fn polyline_grip_count(p: &LwPolyline) -> usize {
    p.vertices.len() + Polyline { vertices: p.vertices.clone(), closed: p.closed }.segments().len().min(p.vertices.len())
}

mod clip;
pub use clip::{ClipArrow, clip_arrow};

/// `e` (a clipped reference) with several boundary grips moved at once: `moves` are
/// `(index, to)` with `index` counted from the first boundary grip, `to` in drawing coordinates.
/// All apply to the boundary as it is now, so two hot corners of one rectangle keep their
/// meaning. `None` when a move is impossible or the result is not a boundary XCLIP accepts.
pub fn stretch_boundary_grips(d: &Drawing, e: &Entity, moves: &[(usize, Vec2)]) -> Option<Entity> {
    clip::stretch(d, e, moves)
}

#[cfg(test)]
mod tests;
