use crate::cmd::helpers::{arc_at, v3};
use crate::cmd::inquiry::fmt_d;
use crate::cmd::own_undo::OwnUndo;

use super::{
    Accept, Arc, EngineError, Entity, EntityKind, Handle, Input, Interactive, Line, PolyVertex, Prompt, Result, Session, Step, Value, Vec2, bad,
    bool_or, ccw_sweep, f64_or, inherit, json, line, line_line_infinite, number, point_param,
};

// ---------------- fillet / chamfer ----------------

/// What CHAMFER takes (as in AutoCAD, not arcs, circles, ellipses or splines).
const CHAMFER_LINES_ONLY: &str =
    "CHAMFER works on lines, rays and xlines (and polylines with the Polyline option); it cannot chamfer arcs, circles, ellipses or splines.";

fn as_line(e: &Entity) -> Option<Line> {
    match &e.kind {
        EntityKind::Line(l) => Some(Line::new(l.a.xy(), l.b.xy())),
        EntityKind::Ray(r) | EntityKind::XLine(r) => Some(half_line(r, Some(true))),
        _ => None,
    }
}

/// Both objects as lines for FILLET and CHAMFER, an xline as the half-line from its base towards
/// the side picked of the corner: a line starting 1e8 away puts the corner ~1e-8 off.
fn fillet_pair(e1: &Entity, p1: Vec2, e2: &Entity, p2: Vec2) -> Option<(Line, Line)> {
    let (l1, l2) = (as_line(e1)?, as_line(e2)?);
    let Some((x, _, _)) = line_line_infinite(l1.a, l1.b, l2.a, l2.b) else { return Some((l1, l2)) };
    let side = |e: &Entity, l: Line, p: Vec2| match &e.kind {
        EntityKind::XLine(r) => {
            let t = r.dir.xy().dot(p - x);
            half_line(r, (t != 0.0).then_some(t > 0.0))
        }
        _ => l,
    };
    Some((side(e1, l1, p1), side(e2, l2, p2)))
}

/// A ray or xline as a line from its base whose far end lies beyond any corner, so that FILLET
/// and CHAMFER keep the picked side; `unbounded_after_fillet` makes the unbounded ends rays
/// again. With no side (a pick on the corner itself), both far ends.
fn half_line(r: &cadcraft_doc::RayLine, forward: Option<bool>) -> Line {
    let (base, dir) = (r.base.xy(), r.dir.xy().normalized());
    match forward {
        Some(true) => Line::new(base, base + dir * 1e8),
        Some(false) => Line::new(base, base - dir * 1e8),
        None => Line::new(base - dir * 1e8, base + dir * 1e8),
    }
}

/// Fillet (or chamfer) two lines. `p1`/`p2` mark the kept side of each line.
pub(crate) fn fillet_lines(
    s: &mut Session,
    (h1, p1): (Handle, Vec2),
    (h2, p2): (Handle, Vec2),
    radius: f64,
    chamfer: Option<(f64, f64)>,
    trim: bool,
) -> Result<Option<Handle>> {
    if crate::cmd::curves::is_locked(s, h1) || crate::cmd::curves::is_locked(s, h2) {
        return Err(EngineError::Other("The object is on a locked layer.".into()));
    }
    let d = s.doc()?;
    let e1 = d.entity(h1).map(|e| (**e).clone()).ok_or_else(|| EngineError::Other("no such object".into()))?;
    let e2 = d.entity(h2).map(|e| (**e).clone()).ok_or_else(|| EngineError::Other("no such object".into()))?;
    let Some((l1, l2)) = fillet_pair(&e1, p1, &e2, p2) else {
        if chamfer.is_none() {
            return crate::cmd::modify2::fillet_curves(s, h1, p1, h2, p2, radius);
        }
        return Err(EngineError::Other(CHAMFER_LINES_ONLY.into()));
    };
    let Some((x, _, _)) = line_line_infinite(l1.a, l1.b, l2.a, l2.b) else {
        if chamfer.is_none() {
            return round_parallel(s, (&e1, l1, p1), (h2, &e2, l2, p2), trim);
        }
        return Err(EngineError::Other("Lines are parallel.".into()));
    };
    // Keep the far end on the picked side of the corner.
    let keep = |l: &Line, p: Vec2| -> Vec2 {
        let ta = (l.a - x).dot(p - x);
        let tb = (l.b - x).dot(p - x);
        if ta >= tb { l.a } else { l.b }
    };
    let k1 = keep(&l1, p1);
    let k2 = keep(&l2, p2);
    let u1 = (k1 - x).normalized();
    let u2 = (k2 - x).normalized();
    // The corner takes `d` of the line that runs from it to `k`. Nothing is changed when a line has
    // less than that, or, when the lines are trimmed, exactly that and would be left with no length
    // (as for parallel lines). The far end `half_line` gave a ray or xline is no limit when the
    // lines are left alone: that side has no end, and the original objects are put back.
    let unbounded_end = |e: &Entity, k: Vec2| match &e.kind {
        EntityKind::Ray(r) | EntityKind::XLine(r) => k == half_line(r, Some(true)).b || k == half_line(r, Some(false)).b,
        _ => false,
    };
    let fits = |e: &Entity, k: Vec2, d: f64| {
        if !trim && unbounded_end(e, k) {
            return true;
        }
        let has = k.dist(x);
        let tol = 1e-12_f64.max(has * 1e-12).max(x.len() * 4.0 * f64::EPSILON);
        d <= tol || if trim { d < has - tol } else { d <= has + tol }
    };
    let mut new_arc = None;
    let (t1, t2) = if let Some((d1, d2)) = chamfer {
        if !(fits(&e1, k1, d1) && fits(&e2, k2, d2)) {
            return Err(EngineError::Other("The chamfer distances are too large.".into()));
        }
        (x + u1 * d1, x + u2 * d2)
    } else if radius <= 1e-12 {
        (x, x)
    } else {
        let half = u1.dot(u2).clamp(-1.0, 1.0).acos() / 2.0;
        if half.sin().abs() < 1e-12 {
            return Err(EngineError::Other("Lines are parallel.".into()));
        }
        let dist = radius / half.tan();
        if !(fits(&e1, k1, dist) && fits(&e2, k2, dist)) {
            return Err(EngineError::Other("Radius is too large.".into()));
        }
        let t1 = x + u1 * dist;
        let t2 = x + u2 * dist;
        let bis = (u1 + u2).normalized();
        let c = x + bis * (radius / half.sin());
        let a1 = c.angle_to(t1);
        let a2 = c.angle_to(t2);
        let ar = if ccw_sweep(a1, a2) <= std::f64::consts::PI { Arc::new(c, radius, a1, a2) } else { Arc::new(c, radius, a2, a1) };
        new_arc = Some(ar);
        (t1, t2)
    };
    let common = e1.common.clone();
    // The corner is worked out in plan; what is left of each object keeps its Z.
    let (new1, new2) = (inherit(&e1.kind, line(k1, t1)), inherit(&e2.kind, line(k2, t2)));
    let end_z = |k: &EntityKind| if let EntityKind::Line(l) = k { l.b.z } else { 0.0 };
    let (z1, z2) = (end_z(&new1), end_z(&new2));
    let doc = s.doc_mut()?;
    doc.modify_entity(h1, |e| e.kind = new1)?;
    doc.modify_entity(h2, |e| e.kind = new2)?;
    let space = s.space();
    let doc = s.doc_mut()?;
    let extra = match (chamfer, new_arc) {
        (Some(_), _) if !t1.near(t2, 1e-12) => Some(EntityKind::Line(cadcraft_doc::Line { a: t1.to3(z1), b: t2.to3(z2) })),
        (None, Some(a)) => Some(arc_at(&a, z1)),
        _ => None,
    };
    if let Some(k) = extra {
        let nh = doc.new_handle();
        if let Some(st) = doc.space_mut(&space) {
            st.push(Entity { handle: nh, common, kind: k });
        }
        return Ok(Some(nh));
    }
    Ok(None)
}

/// FILLET of two parallel lines: a half circle whose diameter is the gap between them joins
/// them, whatever the fillet radius. The first line is left as it is and the arc starts at its end
/// nearest `p1`; the second keeps its end on the side of `p2` and its other end moves onto the
/// arc, so it is trimmed or extended to it (a second line that already ends on the arc and is
/// picked right at that end is left as it is). With `trim` false the second line is not written at
/// all, and the Trim-only refusal (the kept end already on the arc) does not apply. Both lines must
/// lie at one elevation and in one space, which the arc takes.
fn round_parallel(
    s: &mut Session,
    (e1, l1, p1): (&Entity, Line, Vec2),
    (h2, e2, l2, p2): (Handle, &Entity, Line, Vec2),
    trim: bool,
) -> Result<Option<Handle>> {
    let (EntityKind::Line(r1), EntityKind::Line(r2)) = (&e1.kind, &e2.kind) else {
        return Err(EngineError::Other("Rounding parallel rays or xlines is not supported yet.".into()));
    };
    let z = r1.a.z;
    if !z.is_finite() || [r1.b.z, r2.a.z, r2.b.z].iter().any(|w| !w.is_finite() || (w - z).abs() > 1e-9) {
        return Err(EngineError::Other("The lines are not in the same plane.".into()));
    }
    let dir = (l1.b - l1.a).normalized();
    if dir == Vec2::ZERO || l2.a.near(l2.b, 1e-12) {
        return Err(EngineError::Other("Lines are parallel.".into()));
    }
    // The signed distance from the first line to the second.
    let gap = dir.cross(l2.a - l1.a);
    if gap.abs() < 1e-9 {
        return Err(EngineError::Other("The lines are in line: there is no gap to round.".into()));
    }
    let (end1, far1) = if l1.a.dist(p1) <= l1.b.dist(p1) { (l1.a, l1.b) } else { (l1.b, l1.a) };
    let across = dir.perp() * gap.signum();
    let r = gap.abs() / 2.0;
    let c = end1 + across * r;
    let end2 = end1 + across * gap.abs();
    // The half circle bulges out past the first line's end; from `end1` it turns counter-clockwise
    // when that way starts out along `out`.
    let out = (end1 - far1).normalized();
    let (a1, a2) = (c.angle_to(end1), c.angle_to(end2));
    let ar = if (end1 - c).perp().dot(out) > 0.0 { Arc::new(c, r, a1, a2) } else { Arc::new(c, r, a2, a1) };
    // A pick off the tangent keeps the end on its side. A pick on it says nothing about either
    // end, so whichever order the ends are stored in, keep the end that is off the tangent when only
    // one end is on it (the line already ends there and stays as it is), else the end farther from
    // it or, when they are as far, the end along the first line.
    let along = dir.dot(p2 - end2);
    let keep_a = if along.abs() > 1e-9 {
        (l2.a - l2.b).dot(dir) * along > 0.0
    } else {
        let (a_on, b_on) = (l2.a.near(end2, 1e-12), l2.b.near(end2, 1e-12));
        let (da, db) = (l2.a.dist(end2), l2.b.dist(end2));
        if a_on != b_on {
            // Exactly one end is on the tangent: keep the other, however close it is.
            b_on
        } else if (da - db).abs() > 1e-9 {
            da > db
        } else {
            (l2.a - l2.b).dot(far1 - end1) > 0.0
        }
    };
    // Only trimming would leave the second line with no length; with No trim neither line changes.
    if trim && (if keep_a { l2.a } else { l2.b }).near(end2, 1e-12) {
        return Err(EngineError::Other("The second line would have no length left.".into()));
    }
    // The arc goes where the lines are, which need not be the current space (JSON handles).
    let d = s.doc()?;
    let space = match (d.space_of(e1.handle), d.space_of(h2)) {
        (Some(a), Some(b)) if a == b => a,
        _ => return Err(EngineError::Other("The lines are not in the same space.".into())),
    };
    let common = e1.common.clone();
    let doc = s.doc_mut()?;
    // Only the moved end changes, so the second line keeps its direction and its kept end. With No
    // trim it is not changed at all, so no line is ever written with no length.
    if trim {
        doc.modify_entity(h2, |e| {
            if let EntityKind::Line(l) = &mut e.kind {
                let moved = if keep_a { &mut l.b } else { &mut l.a };
                (moved.x, moved.y) = (end2.x, end2.y);
            }
        })?;
    }
    let kind = arc_at(&ar, z);
    let nh = doc.new_handle();
    if let Some(st) = doc.space_mut(&space) {
        st.push(Entity { handle: nh, common, kind });
    }
    Ok(Some(nh))
}

fn h_param(p: &Value, k: &str) -> Option<Handle> {
    p.get(k).and_then(|v| v.as_str().and_then(Handle::parse_hex).or_else(|| v.as_u64().map(Handle)))
}

pub(super) fn run_fillet(s: &mut Session, p: &Value) -> Result<Value> {
    if bool_or(p, "polyline", false) {
        let h = h_param(p, "handle").or_else(|| h_param(p, "h1")).ok_or_else(|| bad("fillet", "`handle` (polyline) is required"))?;
        let r = f64_or(p, "radius", s.doc()?.header.f64("FILLETRAD", 0.0));
        let n = crate::cmd::modify2::fillet_polyline(s, h, r)?;
        return Ok(json!({ "filleted": n }));
    }
    let h1 = h_param(p, "h1").ok_or_else(|| bad("fillet", "`h1` is required"))?;
    let h2 = h_param(p, "h2").ok_or_else(|| bad("fillet", "`h2` is required"))?;
    let r = f64_or(p, "radius", s.doc()?.header.f64("FILLETRAD", 0.0));
    let p1 = point_param(p, "p1").unwrap_or_default();
    let p2 = point_param(p, "p2").unwrap_or_default();
    let a = fillet_corner(s, h1, p1, h2, p2, r, None, bool_or(p, "trim", true))?;
    Ok(json!({ "arc": a.map(|h| h.hex()) }))
}

pub(super) fn run_chamfer(s: &mut Session, p: &Value) -> Result<Value> {
    let cut = match (p.get("length").and_then(Value::as_f64), p.get("angle").and_then(Value::as_f64)) {
        (Some(len), Some(deg)) if len.is_finite() && len >= 0.0 && deg.is_finite() && (0.0..180.0).contains(&deg) => {
            ChamferCut::Angle(len, deg.to_radians())
        }
        (None, None) => {
            let d1 = f64_or(p, "d1", s.doc()?.header.f64("CHAMFERA", 0.0));
            let d2 = f64_or(p, "d2", d1);
            if !(d1.is_finite() && d1 >= 0.0 && d2.is_finite() && d2 >= 0.0) {
                return Err(bad("chamfer", "`d1` and `d2` must be >= 0"));
            }
            ChamferCut::Dist(d1, d2)
        }
        _ => return Err(bad("chamfer", "`length` (>= 0) and `angle` (degrees, 0 to 180) go together")),
    };
    if bool_or(p, "polyline", false) {
        let h = h_param(p, "handle").or_else(|| h_param(p, "h1")).ok_or_else(|| bad("chamfer", "`handle` (polyline) is required"))?;
        return Ok(json!({ "chamfered": chamfer_polyline(s, h, cut)? }));
    }
    let h1 = h_param(p, "h1").ok_or_else(|| bad("chamfer", "`h1` is required"))?;
    let h2 = h_param(p, "h2").ok_or_else(|| bad("chamfer", "`h2` is required"))?;
    let p1 = point_param(p, "p1").unwrap_or_default();
    let p2 = point_param(p, "p2").unwrap_or_default();
    let a = fillet_corner(s, h1, p1, h2, p2, 0.0, Some(cut), bool_or(p, "trim", true))?;
    Ok(json!({ "line": a.map(|h| h.hex()) }))
}

/// A FILLET/CHAMFER option prompt opened from the select prompts.
#[derive(Clone, Copy, PartialEq)]
enum FilletAsk {
    /// "Enter Trim mode option [Trim/No trim]" (TRIMMODE).
    Trim,
    /// CHAMFER "Enter trim method [Distance/Angle]" (CHAMMODE).
    Method,
    /// CHAMFER Angle: the length on the first line (CHAMFERC), then the angle (CHAMFERD).
    Length,
    Angle,
}

pub(super) struct FilletM {
    chamfer: bool,
    first: Option<(Handle, Vec2)>,
    /// Asking for the radius (FILLET) or a chamfer distance: 1 = first, 2 = second.
    asking: u8,
    polyline: bool,
    ask: Option<FilletAsk>,
    /// Multiple: keep asking for pairs until Enter.
    multiple: bool,
    /// Undo: the drawing before each fillet/chamfer made in this command.
    undo: OwnUndo<()>,
    /// Reuse a private drawing for the two picked objects. No copy of the user's
    /// drawing, undo history or references is needed while moving the cursor.
    scratch: std::cell::RefCell<Option<Box<Session>>>,
}

impl FilletM {
    pub(super) fn new(_s: &Session, chamfer: bool) -> Self {
        FilletM {
            chamfer,
            first: None,
            asking: 0,
            polyline: false,
            ask: None,
            multiple: false,
            undo: OwnUndo::default(),
            scratch: Default::default(),
        }
    }

    fn pick(s: &Session, p: Vec2) -> Result<Option<Handle>> {
        let aperture = s.pixel_size() * s.settings.pickbox.max(1.0) * 1.5;
        s.pick_object(&s.space(), p, aperture)
    }

    fn settings(&self, s: &Session) -> Result<(f64, Option<ChamferCut>, bool)> {
        let radius = s.doc()?.header.f64("FILLETRAD", 0.0);
        let cut = if self.chamfer { Some(chamfer_cut(s)?) } else { None };
        Ok((radius, cut, trim_mode(s)))
    }

    /// Try exactly the edit a second pick would make. This also covers a pair of
    /// segments on the same polyline and a corner that turns two objects into one.
    fn preview_corner(&self, s: &Session, cursor: Vec2) -> Option<Vec<Entity>> {
        let (first, p) = self.first?;
        if self.asking != 0 || self.ask.is_some() || self.polyline || !cursor.is_finite() {
            return None;
        }
        let doc = s.doc().ok()?;
        let second = Self::pick(s, cursor).ok()??;
        if doc.space_of(first)? != s.space() || crate::cmd::curves::is_locked(s, first) || crate::cmd::curves::is_locked(s, second) {
            return None;
        }
        let (one, two) = (doc.entity(first)?, doc.entity(second)?);
        if first == second && !matches!(one.kind, EntityKind::LwPolyline(_)) {
            return None;
        }
        let (radius, cut, trim) = self.settings(s).ok()?;
        let mut slot = self.scratch.try_borrow_mut().ok()?;
        let work = slot.get_or_insert_with(Box::default);
        let d = work.doc_mut().ok()?;
        // A corner leaves at most three objects. Keep the store's indexes
        // allocated for the next pointer move.
        while let Some(h) = d.model.last().map(|e| e.handle) {
            d.model.remove(h)?;
        }
        let mut copy = |e: &Entity| match &e.kind {
            EntityKind::Line(_)
            | EntityKind::XLine(_)
            | EntityKind::Ray(_)
            | EntityKind::LwPolyline(_)
            | EntityKind::Arc(_)
            | EntityKind::Circle(_)
            | EntityKind::Ellipse(_)
            | EntityKind::Spline(_) => {
                // A polyline's elevation is measured along its extrusion.
                let common = cadcraft_doc::Common { extrusion: e.common.extrusion, ..Default::default() };
                d.add(&cadcraft_doc::Space::Model, common, e.kind.clone()).ok()
            }
            _ => None,
        };
        let a = copy(one)?;
        let b = if first == second { a } else { copy(two)? };
        fillet_corner(work, a, p, b, cursor, radius, cut, trim).ok()?;
        // No trim leaves both inputs untouched. Parallel lines can also keep
        // one of the originals. Draw just what changes and the new corner.
        let changed = work.doc().ok()?.model.iter().filter(|e| (e.handle != a || e.kind != one.kind) && (e.handle != b || e.kind != two.kind));
        // A trimmed polyline still measures elevation along its extrusion.
        // Keep the current preview style, without exposing scratch handles.
        let common = s.current_common();
        Some(
            changed
                .map(|e| Entity {
                    handle: Handle(0),
                    common: cadcraft_doc::Common { extrusion: e.common.extrusion, ..common.clone() },
                    kind: e.kind.clone(),
                })
                .collect(),
        )
    }

    /// One fillet/chamfer done: carry on in Multiple mode, else finish.
    fn next(&mut self, s: &mut Session, before: std::sync::Arc<cadcraft_doc::Drawing>) -> Step {
        self.undo.push(before, ());
        self.first = None;
        self.polyline = false;
        s.set_selection(Vec::new());
        if self.multiple { Step::Continue } else { Step::Done }
    }
}

/// TRIMMODE: FILLET and CHAMFER trim or extend the selected objects to the new corner (default).
fn trim_mode(s: &Session) -> bool {
    s.try_doc().map(|d| d.header.i64("TRIMMODE", 1) != 0).unwrap_or(true)
}

/// FILLET's current mode and radius as displayed above the command prompt.
fn fillet_settings(s: &Session) -> Result<String> {
    let d = s.doc()?;
    let mode = if trim_mode(s) { "TRIM" } else { "NOTRIM" };
    Ok(format!("Current settings: Mode = {mode}, Radius = {}", fmt_d(s, d.header.f64("FILLETRAD", 0.0))))
}

/// The chamfer CHAMFER uses now: two distances, or length and angle when CHAMMODE = 1.
fn chamfer_cut(s: &Session) -> Result<ChamferCut> {
    let h = &s.doc()?.header;
    Ok(if h.i64("CHAMMODE", 0) == 1 {
        ChamferCut::Angle(h.f64("CHAMFERC", 0.0), h.f64("CHAMFERD", 0.0))
    } else {
        ChamferCut::Dist(h.f64("CHAMFERA", 0.0), h.f64("CHAMFERB", 0.0))
    })
}

impl Interactive for FilletM {
    fn holds_point(&self) -> bool {
        self.first.is_some()
    }
    fn name(&self) -> &'static str {
        if self.chamfer { "CHAMFER" } else { "FILLET" }
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        s.set_selection(Vec::new());
        let trim = trim_mode(s);
        let d = s.doc()?;
        let msg = if self.chamfer {
            let mode = if trim { "TRIM" } else { "NOTRIM" };
            if d.header.i64("CHAMMODE", 0) == 1 {
                let (au, ap) = (d.header.i64("AUNITS", 0), d.header.i64("AUPREC", 0));
                let a = crate::units::format_angle(d.header.f64("CHAMFERD", 0.0), au, ap);
                format!("({mode} mode) Current chamfer Length = {}, Angle = {a}", fmt_d(s, d.header.f64("CHAMFERC", 0.0)))
            } else {
                let dist = |k: &str| fmt_d(s, d.header.f64(k, 0.0));
                format!("({mode} mode) Current chamfer Dist1 = {}, Dist2 = {}", dist("CHAMFERA"), dist("CHAMFERB"))
            }
        } else {
            fillet_settings(s)?
        };
        s.echo(msg);
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        // The radius and distances are remembered in the drawing (FILLETRAD, CHAMFERA/B) and
        // offered as defaults; the second chamfer distance defaults to the first.
        if self.asking > 0 {
            let hdr = |k: &str| s.try_doc().map(|d| d.header.f64(k, 0.0)).unwrap_or(0.0);
            let (msg, v) = match (self.chamfer, self.asking) {
                (false, _) => ("Specify fillet radius", hdr("FILLETRAD")),
                (true, 1) => ("Specify first chamfer distance", hdr("CHAMFERA")),
                (true, _) => ("Specify second chamfer distance", hdr("CHAMFERA")),
            };
            return Prompt::new(msg, Accept::NUMBER).default(fmt_d(s, v));
        }
        let hdr_i = |k: &str, dflt: i64| s.try_doc().map(|d| d.header.i64(k, dflt)).unwrap_or(dflt);
        match self.ask {
            Some(FilletAsk::Trim) => {
                let cur = if trim_mode(s) { "Trim" } else { "No trim" };
                return Prompt::new("Enter Trim mode option", Accept::TEXT).kw(&["Trim", "No trim"]).default(cur);
            }
            Some(FilletAsk::Method) => {
                let cur = if hdr_i("CHAMMODE", 0) == 1 { "Angle" } else { "Distance" };
                return Prompt::new("Enter trim method", Accept::TEXT).kw(&["Distance", "Angle"]).default(cur);
            }
            Some(FilletAsk::Length) => {
                let v = s.try_doc().map(|d| d.header.f64("CHAMFERC", 0.0)).unwrap_or(0.0);
                return Prompt::new("Specify chamfer length on the first line", Accept::NUMBER).default(fmt_d(s, v));
            }
            Some(FilletAsk::Angle) => {
                let (a, au, ap) =
                    s.try_doc().map(|d| (d.header.f64("CHAMFERD", 0.0), d.header.i64("AUNITS", 0), d.header.i64("AUPREC", 0))).unwrap_or((0.0, 0, 0));
                return Prompt::new("Specify chamfer angle from the first line", Accept::NUMBER).default(crate::units::format_angle(a, au, ap));
            }
            None => {}
        }
        if self.polyline {
            return Prompt::new("Select 2D polyline", Accept::POINT);
        }
        match (self.first, self.chamfer) {
            (None, false) => Prompt::new("Select first object", Accept::POINT).kw(&["Undo", "Polyline", "Radius", "Trim", "Multiple"]),
            (None, true) => {
                Prompt::new("Select first line", Accept::POINT).kw(&["Undo", "Polyline", "Distance", "Angle", "Trim", "mEthod", "Multiple"])
            }
            (Some(_), false) => Prompt::new("Select second object or shift-select to apply corner", Accept::POINT).kw(&["Radius"]),
            (Some(_), true) => Prompt::new("Select second line or shift-select to apply corner", Accept::POINT).kw(&["Distance", "Angle", "Method"]),
        }
    }
    fn before_input(&mut self, s: &Session) {
        self.undo.enter(s);
    }
    fn after_input(&mut self, s: &Session) {
        self.undo.leave(s);
    }
    fn preview_objects(&self, s: &Session, cursor: Vec2) -> Vec<Entity> {
        self.preview_corner(s, cursor).unwrap_or_default()
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if self.asking > 0 {
            // Enter keeps the default.
            let v = match &i {
                Input::Text(t) => Some(
                    number(t).filter(|v| v.is_finite() && *v >= 0.0).ok_or_else(|| EngineError::Other("Requires a non-negative distance.".into()))?,
                ),
                Input::Enter => None,
                _ => return Ok(Step::Continue),
            };
            let d = s.doc_mut()?;
            match (self.chamfer, self.asking) {
                (false, _) => {
                    if let Some(v) = v {
                        d.header.set_f64("FILLETRAD", v);
                        s.echo(fillet_settings(s)?);
                    }
                    self.asking = 0;
                }
                (true, 1) => {
                    if let Some(v) = v {
                        d.header.set_f64("CHAMFERA", v);
                    }
                    self.asking = 2;
                }
                (true, _) => {
                    let v = v.unwrap_or_else(|| d.header.f64("CHAMFERA", 0.0));
                    d.header.set_f64("CHAMFERB", v);
                    self.asking = 0;
                }
            }
            return Ok(Step::Continue);
        }
        if let Some(ask) = self.ask {
            return self.option(s, ask, i);
        }
        match i {
            Input::Keyword(k) if k == "Radius" || k == "Distance" => {
                if self.chamfer {
                    s.doc_mut()?.header.set_i64("CHAMMODE", 0);
                }
                self.asking = 1;
                Ok(Step::Continue)
            }
            Input::Keyword(k) if k == "Angle" && self.chamfer => {
                s.doc_mut()?.header.set_i64("CHAMMODE", 1);
                self.ask = Some(FilletAsk::Length);
                Ok(Step::Continue)
            }
            Input::Keyword(k) if k == "mEthod" || k == "Method" => {
                self.ask = Some(FilletAsk::Method);
                Ok(Step::Continue)
            }
            Input::Keyword(k) if k == "Trim" => {
                self.ask = Some(FilletAsk::Trim);
                Ok(Step::Continue)
            }
            Input::Keyword(k) if k == "Multiple" => {
                self.multiple = true;
                Ok(Step::Continue)
            }
            Input::Keyword(k) if k == "Polyline" => {
                self.polyline = true;
                Ok(Step::Continue)
            }
            Input::Keyword(k) if k == "Undo" => {
                match self.undo.pop() {
                    Ok((doc, ())) => {
                        crate::cmd::own_undo::put_back(s, doc)?;
                    }
                    Err(why) => s.echo(why),
                }
                self.first = None;
                s.set_selection(Vec::new());
                Ok(Step::Continue)
            }
            Input::Point(p) => {
                let Some(h) = Self::pick(s, p)? else {
                    s.echo("*Invalid selection*");
                    return Ok(Step::Continue);
                };
                if self.polyline {
                    let before = s.state()?.doc.clone();
                    if self.chamfer {
                        let n = chamfer_polyline(s, h, chamfer_cut(s)?)?;
                        s.echo(format!("{n} lines were chamfered"));
                    } else {
                        let r = s.doc()?.header.f64("FILLETRAD", 0.0);
                        let n = crate::cmd::modify2::fillet_polyline(s, h, r)?;
                        s.echo(format!("{n} lines were filleted"));
                    }
                    return Ok(self.next(s, before));
                }
                match self.first {
                    None => {
                        self.first = Some((h, p));
                        s.set_selection(vec![h]);
                        Ok(Step::Continue)
                    }
                    Some((h1, p1)) => {
                        let (r, cut, trim) = self.settings(s)?;
                        let before = s.state()?.doc.clone();
                        match fillet_corner(s, h1, p1, h, p, r, cut, trim) {
                            Ok(_) => Ok(self.next(s, before)),
                            Err(e) => {
                                s.echo(e.to_string());
                                self.first = None;
                                s.set_selection(Vec::new());
                                Ok(Step::Continue)
                            }
                        }
                    }
                }
            }
            Input::Enter => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
}

impl FilletM {
    /// Input at a Trim / Method / Length / Angle option prompt; Enter keeps the current value.
    fn option(&mut self, s: &mut Session, ask: FilletAsk, i: Input) -> Result<Step> {
        let text = match &i {
            Input::Keyword(k) | Input::Text(k) => k.trim().to_ascii_lowercase(),
            Input::Enter => String::new(),
            _ => return Ok(Step::Continue),
        };
        let invalid = || EngineError::Other("Invalid option keyword.".into());
        let flag = |yes: &str, no: &str| -> Result<Option<i64>> {
            if text.is_empty() {
                Ok(None)
            } else if text.starts_with(yes) {
                Ok(Some(1))
            } else if text.starts_with(no) {
                Ok(Some(0))
            } else {
                Err(invalid())
            }
        };
        let au = s.angle_settings();
        let d = s.doc_mut()?;
        self.ask = None;
        match ask {
            FilletAsk::Trim => {
                if let Some(v) = flag("t", "n")? {
                    d.header.set_i64("TRIMMODE", v);
                    if !self.chamfer {
                        s.echo(fillet_settings(s)?);
                    }
                }
            }
            FilletAsk::Method => {
                if let Some(v) = flag("a", "d")? {
                    d.header.set_i64("CHAMMODE", v);
                }
            }
            FilletAsk::Length => {
                if !text.is_empty() {
                    let v = number(&text)
                        .filter(|v| v.is_finite() && *v >= 0.0)
                        .ok_or_else(|| EngineError::Other("Requires a non-negative distance.".into()))?;
                    d.header.set_f64("CHAMFERC", v);
                }
                self.ask = Some(FilletAsk::Angle);
            }
            FilletAsk::Angle => {
                if !text.is_empty() {
                    let a = au
                        .amount(&text)
                        .filter(|a| a.is_finite() && *a >= 0.0 && *a < std::f64::consts::PI)
                        .ok_or_else(|| EngineError::Other("Requires an angle from 0 to 180 degrees.".into()))?;
                    d.header.set_f64("CHAMFERD", a);
                }
            }
        }
        Ok(Step::Continue)
    }
}

/// How CHAMFER cuts a corner: two distances, or a length on the first line and an angle
/// (radians) from it.
#[derive(Clone, Copy, Debug)]
enum ChamferCut {
    Dist(f64, f64),
    Angle(f64, f64),
}

impl ChamferCut {
    /// The distances back from the corner along the first and second lines, which leave it
    /// along the unit directions `u1` and `u2`.
    fn distances(self, u1: Vec2, u2: Vec2) -> Result<(f64, f64)> {
        match self {
            ChamferCut::Dist(a, b) => Ok((a, b)),
            ChamferCut::Angle(len, ang) => {
                // Triangle corner–t1–t2: the corner angle and the chamfer angle at t1 give t2 by
                // the law of sines.
                let corner = u1.dot(u2).clamp(-1.0, 1.0).acos();
                let s = (corner + ang).sin();
                let d2 = len * ang.sin() / s;
                if corner + ang >= std::f64::consts::PI - 1e-9 || s.abs() < 1e-12 || !d2.is_finite() || d2 < 0.0 {
                    return Err(EngineError::Other("The chamfer angle does not fit this corner.".into()));
                }
                Ok((len, d2))
            }
        }
    }
}

/// FILLET (`cut` None) or CHAMFER two objects, honouring TRIMMODE: with `trim` false the new
/// arc or line is added and both objects are left as they were.
#[allow(clippy::too_many_arguments)]
fn fillet_corner(s: &mut Session, h1: Handle, p1: Vec2, h2: Handle, p2: Vec2, r: f64, cut: Option<ChamferCut>, trim: bool) -> Result<Option<Handle>> {
    let dist = cut.map(|c| move |u1: Vec2, u2: Vec2| c.distances(u1, u2));
    if let Some(made) =
        crate::cmd::modify2::fillet_pline(s, h1, p1, h2, p2, r, dist.as_ref().map(|f| f as crate::cmd::modify2::ChamferDistances), trim)?
    {
        return Ok(made);
    }
    let d = s.doc()?;
    let k1 = d.entity(h1).map(|e| e.kind.clone());
    let k2 = d.entity(h2).map(|e| e.kind.clone());
    let pair = || fillet_pair(d.entity(h1)?, p1, d.entity(h2)?, p2);
    let chamfer = match cut {
        None => None,
        Some(c) => {
            let (l1, l2) = pair().ok_or_else(|| EngineError::Other(CHAMFER_LINES_ONLY.into()))?;
            let (x, _, _) = line_line_infinite(l1.a, l1.b, l2.a, l2.b).ok_or_else(|| EngineError::Other("Lines are parallel.".into()))?;
            // The direction along each line towards its picked side.
            let dir = |l: &Line, p: Vec2| if (l.a - x).dot(p - x) >= (l.b - x).dot(p - x) { (l.a - x).normalized() } else { (l.b - x).normalized() };
            Some(c.distances(dir(&l1, p1), dir(&l2, p2))?)
        }
    };
    let lines = pair().is_some();
    let made = fillet_lines(s, (h1, p1), (h2, p2), r, chamfer, trim)?;
    if !trim {
        let doc = s.doc_mut()?;
        for (h, k) in [(h1, k1), (h2, k2)] {
            if let Some(k) = k {
                doc.modify_entity(h, |e| e.kind = k)?;
            }
        }
    } else if lines {
        for (h, k) in [(h1, &k1), (h2, &k2)] {
            if let Some(k) = k {
                unbounded_after_fillet(s, h, k)?;
            }
        }
    }
    Ok(made)
}

/// What FILLET or CHAMFER leaves of a ray or xline `was`, trimmed by `fillet_lines` as a line to
/// the corner: a ray where the picked side is unbounded, as in AutoCAD (#1235).
fn unbounded_after_fillet(s: &mut Session, h: Handle, was: &EntityKind) -> Result<()> {
    let (EntityKind::Ray(r) | EntityKind::XLine(r)) = was else { return Ok(()) };
    // The far end `half_line` gave it, if `fillet_lines` kept one; a ray never has the backward one.
    let far = [half_line(r, Some(true)).b, half_line(r, Some(false)).b];
    let doc = s.doc_mut()?;
    let Some(EntityKind::Line(l)) = doc.entity(h).map(|e| e.kind.clone()) else { return Ok(()) };
    let (kept, t) = match (l.a.xy(), l.b.xy()) {
        (a, b) if far.contains(&a) => (a, b),
        (a, b) if far.contains(&b) => (b, a),
        _ => return Ok(()),
    };
    let ray = cadcraft_doc::RayLine { base: v3(t), dir: v3((kept - t).normalized()) };
    doc.modify_entity(h, |e| e.kind = inherit(was, EntityKind::Ray(ray)))?;
    Ok(())
}

/// CHAMFER Polyline: cut every corner between two straight segments of a 2D polyline. Returns
/// how many corners were chamfered.
fn chamfer_polyline(s: &mut Session, h: Handle, cut: ChamferCut) -> Result<usize> {
    let d = s.doc()?;
    let e = d.entity(h).ok_or_else(|| EngineError::Other("no such object".into()))?;
    if d.layer(&e.common.layer).is_some_and(|l| l.locked) {
        return Err(EngineError::Other("The object is on a locked layer.".into()));
    }
    let EntityKind::LwPolyline(pl) = &e.kind else { return Err(EngineError::Other("Select a 2D polyline.".into())) };
    let vs = &pl.vertices;
    let n = vs.len();
    if n < 3 {
        return Ok(0);
    }
    let at = |i: usize| vs.get(i % n).copied().unwrap_or_default();
    // Distances cut back from each corner along the incoming and outgoing segments.
    let mut cuts = vec![(0.0f64, 0.0f64); n];
    for (i, c) in cuts.iter_mut().enumerate() {
        if !pl.closed && (i == 0 || i + 1 == n) {
            continue;
        }
        let (prev, cur, next) = (at(i + n - 1), at(i), at(i + 1));
        if prev.bulge.abs() > 1e-12 || cur.bulge.abs() > 1e-12 {
            continue;
        }
        let u1 = (prev.p - cur.p).normalized();
        let u2 = (next.p - cur.p).normalized();
        if u1 == Vec2::ZERO || u2 == Vec2::ZERO || u1.dot(u2) < -1.0 + 1e-9 {
            continue;
        }
        if let Ok(ab) = cut.distances(u1, u2) {
            *c = ab;
        }
    }
    // Drop chamfers that do not fit their segments.
    for i in 0..n {
        let j = (i + 1) % n;
        let seg = at(i).p.dist(at(j).p);
        let (out_i, in_j) = (cuts.get(i).map_or(0.0, |c| c.1), cuts.get(j).map_or(0.0, |c| c.0));
        if out_i + in_j > seg + 1e-9 {
            for k in [i, j] {
                if let Some(c) = cuts.get_mut(k) {
                    *c = (0.0, 0.0);
                }
            }
        }
    }
    let mut out: Vec<PolyVertex> = Vec::with_capacity(n * 2);
    let mut count = 0;
    for i in 0..n {
        let v = at(i);
        let (a, b) = cuts.get(i).copied().unwrap_or_default();
        if a <= 1e-12 && b <= 1e-12 {
            out.push(v);
            continue;
        }
        let t1 = v.p + (at(i + n - 1).p - v.p).normalized() * a;
        let t2 = v.p + (at(i + 1).p - v.p).normalized() * b;
        out.push(PolyVertex { p: t1, bulge: 0.0, ..v });
        out.push(PolyVertex { p: t2, bulge: 0.0, ..v });
        count += 1;
    }
    let was = std::collections::HashMap::from([(h, pl.clone())]);
    let mut npl = pl.clone();
    npl.vertices = out;
    s.doc_mut()?.modify_entity(h, |e| e.kind = EntityKind::LwPolyline(npl))?;
    crate::assoc::follow_step(s, &was, false)?;
    Ok(count)
}
