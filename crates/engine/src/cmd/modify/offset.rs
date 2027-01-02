use super::{
    Accept, Arc, EngineError, Entity, EntityKind, Handle, Input, Interactive, Line, PolyVertex, Polyline, Prompt, Result, Segment, Session, Step,
    Value, Vec2, arc, bad, bool_or, ccw_sweep, circle, f64_req, intersect_ext, json, line, lwpoly, number, point_req, str_param, targets, v3,
};
use crate::cmd::own_undo::OwnUndo;

/// The target error for fitting the offset of a spline of this `size` at `dist`: a hundredth of
/// the distance, within what can be told apart at the size of the copy.
fn spline_offset_tol(size: f64, dist: f64) -> f64 {
    let size = size + dist.abs();
    (dist.abs() * 1e-2).max(size * 1e-8).min(size * 1e-4)
}

/// Points of the smooth curve OFFSET draws through a spline's parallel curve when no spline
/// follows it: [`FALLBACK_POINTS`], and on a chain of Béziers (an imported SVG path)
/// [`FALLBACK_POINTS_PER_SPAN`] for each knot span of a long one, at most
/// [`MAX_FALLBACK_POINTS`].
const FALLBACK_POINTS: usize = 40;
const FALLBACK_POINTS_PER_SPAN: usize = 8;
const MAX_FALLBACK_POINTS: usize = 2000;

/// Whether OFFSET can work on this kind of object at all.
fn offsettable(k: &EntityKind) -> bool {
    matches!(
        k,
        EntityKind::Line(_)
            | EntityKind::Circle(_)
            | EntityKind::Arc(_)
            | EntityKind::Ellipse(_)
            | EntityKind::LwPolyline(_)
            | EntityKind::Spline(_)
            | EntityKind::XLine(_)
            | EntityKind::Ray(_)
    )
}

/// `ln` moved by `dist` towards `side`. `None` for a line without a direction seen from above, an
/// upright one: its copy would land on it.
fn offset_line(ln: &Line, dist: f64, side: Vec2) -> Option<Line> {
    if (ln.b - ln.a).normalized() == Vec2::ZERO {
        return None;
    }
    Some(ln.offset(if ln.side(side) >= 0.0 { dist } else { -dist }))
}

/// Offset an entity by `dist` towards `side`. Returns the new geometry.
/// `gap` is OFFSETGAPTYPE, used by polylines only.
pub(crate) fn offset_kind(k: &EntityKind, dist: f64, side: Vec2, gap: i64) -> Option<EntityKind> {
    match k {
        EntityKind::Line(l) => {
            let o = offset_line(&Line::new(l.a.xy(), l.b.xy()), dist, side)?;
            Some(line(o.a, o.b))
        }
        EntityKind::Circle(c) => {
            let inside = side.dist(c.center.xy()) < c.radius;
            let r = if inside { c.radius - dist } else { c.radius + dist };
            (r > 1e-12).then(|| circle(c.center.xy(), r))
        }
        EntityKind::Arc(a) => {
            let inside = side.dist(a.center.xy()) < a.radius;
            let r = if inside { a.radius - dist } else { a.radius + dist };
            (r > 1e-12).then(|| arc(&Arc::new(a.center.xy(), r, a.start, a.end)))
        }
        EntityKind::Ellipse(e) => {
            // Approximate with a polyline offset of the tessellation.
            let ge = cadcraft_geom::Ellipse { center: e.center.xy(), major: e.major.xy(), ratio: e.ratio, start: e.start, end: e.end };
            // Inside = on the centre side of the full ellipse, even for an open arc.
            let inside = {
                let a = e.major.xy().len();
                let b = a * e.ratio.abs();
                let u = e.major.xy().normalized();
                let d = side - e.center.xy();
                let (x, y) = (d.dot(u) * b, d.dot(u.perp()) * a);
                x * x + y * y < (a * b) * (a * b)
            };
            // offset_points shifts along the left normal, which points into a counter-clockwise ellipse.
            let mut pts = Vec::new();
            ge.tessellate(e.major.xy().len() * 1e-3, &mut pts);
            let off = offset_points(&pts, if inside { dist } else { -dist }, ge.is_full());
            Some(lwpoly(off.into_iter().map(PolyVertex::new).collect(), ge.is_full()))
        }
        EntityKind::LwPolyline(p) => {
            let pl = Polyline { vertices: p.vertices.clone(), closed: p.closed };
            let left = picked_left(&pl.segments(), p.closed, side)?;
            let d = if left { dist } else { -dist };
            offset_polyline(&pl, d, gap).map(|vs| {
                let mut k = lwpoly(vs, p.closed);
                if let EntityKind::LwPolyline(n) = &mut k {
                    n.const_width = p.const_width;
                }
                k
            })
        }
        EntityKind::Spline(sp) => {
            let pts = sp.tessellate(1e-3);
            let segs: Vec<Segment> = pts.windows(2).filter_map(|w| Some(Segment::Line(Line::new(*w.first()?, *w.get(1)?)))).collect();
            let left = picked_left(&segs, sp.closed, side)?;
            let d = if left { dist } else { -dist };
            // The adaptive fit adds points where the error exceeds the target.
            let size = sp.bounds();
            let tol = spline_offset_tol(size.min.dist(size.max), dist);
            // At a corner, or past the centre of a bend, the parallel curve is not smooth: a
            // spline through evenly spread points of it smooths it over, on a chain of Béziers
            // with more points the more curves it has. A closed spline stays closed (periodic)
            // both ways, smooth across its start point.
            let most = if sp.is_bezier_chain() {
                let spans = sp.knots.windows(2).filter(|w| matches!(w, [a, b] if b > a)).count();
                (spans * FALLBACK_POINTS_PER_SPAN).clamp(FALLBACK_POINTS, MAX_FALLBACK_POINTS)
            } else {
                FALLBACK_POINTS
            };
            Some(EntityKind::Spline(
                sp.offset(d, tol).unwrap_or_else(|| cadcraft_geom::Spline::from_fit(&decimate(&offset_points(&pts, d, sp.closed), most), sp.closed)),
            ))
        }
        EntityKind::XLine(r) | EntityKind::Ray(r) => {
            let o = offset_line(&Line::new(r.base.xy(), r.base.xy() + r.dir.xy()), dist, side)?;
            let rl = cadcraft_doc::RayLine { base: v3(o.a), dir: r.dir };
            Some(if matches!(k, EntityKind::XLine(_)) { EntityKind::XLine(rl) } else { EntityKind::Ray(rl) })
        }
        _ => None,
    }
}

/// Whether `side` is left of the path `segs`, judged at the point nearest it. At a vertex the two
/// segments meeting there are equally near, so the side is judged against their mean direction, or
/// where the path turns straight back, by which side of the narrow gap between them it is on.
fn picked_left(segs: &[Segment], closed: bool, side: Vec2) -> Option<bool> {
    // Zero-length segments have no direction.
    let segs: Vec<&Segment> = segs.iter().filter(|s| s.len() > 1e-12).collect();
    let (i, seg) = segs.iter().enumerate().min_by(|(_, a), (_, b)| a.closest(side).dist(side).total_cmp(&b.closest(side).dist(side)))?;
    let c = seg.closest(side);
    // An open path whose ends meet goes on across them too.
    let closed =
        closed || matches!((segs.first(), segs.last()), (Some(a), Some(b)) if segs.len() > 1 && a.start().dist(b.end()) <= 1e-9 * (1.0 + a.len()));
    let tangent_at = |s: &Segment, p: Vec2| match s {
        Segment::Line(l) => l.dir(),
        Segment::Arc { arc, ccw } => {
            let r = (p - arc.center).perp().normalized();
            if *ccw { r } else { -r }
        }
    };
    let own = tangent_at(seg, c);
    let n = segs.len();
    let near = |p: Vec2| c.dist(p) <= 1e-9 * (1.0 + seg.len());
    let prev = if i > 0 {
        segs.get(i - 1)
    } else if closed {
        segs.get(n.saturating_sub(1))
    } else {
        None
    };
    let next = if i + 1 < n {
        segs.get(i + 1)
    } else if closed {
        segs.first()
    } else {
        None
    };
    // The segments before and after the vertex, when the nearest point is one.
    let (before, after) = if near(seg.start())
        && let Some(s) = prev
    {
        (*s, *seg)
    } else if near(seg.end())
        && let Some(s) = next
    {
        (*seg, *s)
    } else {
        return Some(own.cross(side - c) > 0.0);
    };
    let mut t = tangent_at(before, before.end()) + tangent_at(after, after.start());
    if t.len() < 1e-6 {
        // Straight back: the directions cancel, so take the way across the gap, from a point on
        // the segment before the vertex to one as far from it on the segment after.
        let d = 1e-3 * before.len().min(after.len());
        t = (after.at(d / after.len()) - c).normalized() - (before.at(1.0 - d / before.len()) - c).normalized();
        if t.len() < 1e-9 {
            t = own; // A line folded back on itself.
        }
    }
    Some(t.cross(side - c) > 0.0)
}

fn decimate(pts: &[Vec2], max: usize) -> Vec<Vec2> {
    if pts.len() <= max {
        return pts.to_vec();
    }
    let step = pts.len() as f64 / max as f64;
    let mut v: Vec<Vec2> = (0..max).filter_map(|i| pts.get((i as f64 * step) as usize).copied()).collect();
    if let Some(l) = pts.last() {
        v.push(*l);
    }
    v
}

pub(super) fn offset_points(pts: &[Vec2], d: f64, closed: bool) -> Vec<Vec2> {
    let n = pts.len();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let p = pts.get(i).copied().unwrap_or_default();
        let prev = if i > 0 {
            pts.get(i - 1)
        } else if closed {
            pts.get(n.saturating_sub(2))
        } else {
            None
        };
        let next = if i + 1 < n {
            pts.get(i + 1)
        } else if closed {
            pts.get(1)
        } else {
            None
        };
        let t = match (prev, next) {
            (Some(a), Some(b)) => (*b - *a).normalized(),
            (None, Some(b)) => (*b - p).normalized(),
            (Some(a), None) => (p - *a).normalized(),
            _ => Vec2::X,
        };
        out.push(p + t.perp() * d);
    }
    out
}

/// Offset a polyline: offset each segment, then join neighbours at their intersections. `gap`
/// (OFFSETGAPTYPE) fills the gap at the outside of a corner between two lines: 0 extends both
/// copies to meet, 1 inserts an arc of radius `d` centred on the corner, 2 inserts a chamfer line.
pub(crate) fn offset_polyline(pl: &Polyline, d: f64, gap: i64) -> Option<Vec<PolyVertex>> {
    let pairs: Vec<(Segment, Segment)> = pl.segments().iter().filter_map(|s| s.offset(d).map(|o| (*s, o))).collect();
    if pairs.is_empty() {
        return None;
    }
    let segs: Vec<Segment> = pairs.iter().map(|(_, o)| *o).collect();
    let n = segs.len();
    // At each joint: where the previous copy ends, an optional fill vertex (its start and bulge),
    // and where this copy starts.
    let mut joints: Vec<(Vec2, Option<PolyVertex>, Vec2)> = Vec::with_capacity(n);
    for i in 0..n {
        let s = segs.get(i)?;
        joints.push(if i == 0 && !pl.closed {
            (s.start(), None, s.start())
        } else {
            let prev = segs.get((i + n - 1) % n)?;
            let corner = pairs.get(i)?.0.start();
            // Only two segments that meet in the source have a corner to fill (a collapsed arc
            // between them leaves none).
            let adjacent = pairs.get((i + n - 1) % n)?.0.end().near(corner, 1e-9);
            match gap_fill(prev, s, corner, d.abs(), if adjacent { gap } else { 0 }) {
                Some((a, fill, b)) => (a, Some(fill), b),
                None => {
                    let j = join_point(prev, s).unwrap_or(s.start());
                    (j, None, j)
                }
            }
        });
    }
    let mut verts: Vec<PolyVertex> = Vec::new();
    for i in 0..n {
        let s = segs.get(i)?;
        let start = joints.get(i)?.2;
        let next = if i + 1 < n {
            joints.get(i + 1)
        } else if pl.closed {
            joints.first()
        } else {
            None
        };
        let end = next.map_or(s.end(), |j| j.0);
        let bulge = match s {
            Segment::Line(_) => 0.0,
            Segment::Arc { arc, ccw } => {
                // The joined endpoints may have moved along the circle: take the sweep between them.
                let sweep = if start.near(end, 1e-9) {
                    arc.sweep()
                } else if *ccw {
                    ccw_sweep(arc.center.angle_to(start), arc.center.angle_to(end))
                } else {
                    ccw_sweep(arc.center.angle_to(end), arc.center.angle_to(start))
                };
                cadcraft_geom::arc_to_bulge(if *ccw { sweep } else { -sweep })
            }
        };
        verts.push(PolyVertex { p: start, bulge, start_width: 0.0, end_width: 0.0 });
        if let Some(fill) = next.and_then(|j| j.1) {
            verts.push(fill);
        }
    }
    if !pl.closed {
        verts.push(PolyVertex::new(segs.last()?.end()));
    }
    Some(verts)
}

/// The OFFSETGAPTYPE fill between the offset copies `a` and `b` of two lines meeting at `corner`,
/// when the copies leave a gap (the outside of the turn): where `a` ends, the fill vertex, and
/// where `b` starts. `None` keeps the extended join.
fn gap_fill(a: &Segment, b: &Segment, corner: Vec2, d: f64, gap: i64) -> Option<(Vec2, PolyVertex, Vec2)> {
    let (Segment::Line(la), Segment::Line(lb)) = (a, b) else { return None };
    if gap == 0 || la.a.near(la.b, 1e-12) || lb.a.near(lb.b, 1e-12) || a.end().near(b.start(), 1e-9) {
        return None;
    }
    let (ta, tb) = (la.dir(), lb.dir());
    let j = join_point(a, b)?;
    if (j - la.b).dot(ta) <= 1e-9 {
        return None;
    }
    let (ra, rb) = (la.b - corner, lb.a - corner);
    match gap {
        1 => {
            let sweep = ra.cross(rb).atan2(ra.dot(rb));
            Some((la.b, PolyVertex::with_bulge(la.b, cadcraft_geom::arc_to_bulge(sweep)), lb.a))
        }
        2 => {
            // The chamfer is the line at distance `d` from the corner, square to the bisector.
            let m = (ra + rb).normalized();
            let (ka, kb) = (ta.dot(m), tb.dot(m));
            if ka.abs() < 1e-9 || kb.abs() < 1e-9 {
                return None;
            }
            let pa = la.b + ta * ((d - ra.dot(m)) / ka);
            let pb = lb.a + tb * ((d - rb.dot(m)) / kb);
            Some((pa, PolyVertex::new(pa), pb))
        }
        _ => None,
    }
}

fn join_point(a: &Segment, b: &Segment) -> Option<Vec2> {
    if a.end().near(b.start(), 1e-9) {
        return Some(b.start());
    }
    let hits = intersect_ext(a, b, true);
    hits.into_iter().min_by(|x, y| x.dist(a.end()).total_cmp(&y.dist(a.end())))
}

pub(super) fn run_offset(s: &mut Session, p: &Value) -> Result<Value> {
    let h = targets(s, p)?.first().copied().ok_or_else(|| bad("offset", "`handle` is required"))?;
    let dist = f64_req("offset", p, "distance")?;
    if dist == 0.0 {
        return Err(bad("offset", "Requires a positive distance."));
    }
    let side = point_req("offset", p, "side")?;
    let e = s.doc()?.entity(h).map(|e| (**e).clone()).ok_or_else(|| bad("offset", "no such object"))?;
    let gap = s.doc()?.header.i64("OFFSETGAPTYPE", 0);
    let k = offset_kind(&e.kind, dist.abs(), side, gap).ok_or_else(|| bad("offset", "cannot offset that object"))?;
    let current_layer = match str_param(p, "layer").map(str::to_ascii_lowercase).as_deref() {
        None | Some("source") => false,
        Some("current") => true,
        Some(_) => return Err(bad("offset", "`layer` is \"source\" or \"current\"")),
    };
    let nh = add_offset(s, &e, k, current_layer, bool_or(p, "erase", false))?;
    Ok(json!({ "handle": nh.hex() }))
}

/// The copy at the source's height, as AutoCAD 2024's OFFSET makes it: a line's end Zs, an arc's
/// or circle's centre Z, a polyline's elevation (an ellipse's offset, a polyline, at its centre Z).
fn keep_z(src: &EntityKind, k: &mut EntityKind) {
    match (src, k) {
        (EntityKind::Line(s), EntityKind::Line(l)) => {
            l.a.z = s.a.z;
            l.b.z = s.b.z;
        }
        (EntityKind::Circle(s), EntityKind::Circle(c)) => c.center.z = s.center.z,
        (EntityKind::Arc(s), EntityKind::Arc(a)) => a.center.z = s.center.z,
        (EntityKind::LwPolyline(s), EntityKind::LwPolyline(p)) => p.elevation = s.elevation,
        (EntityKind::Ellipse(s), EntityKind::LwPolyline(p)) => p.elevation = s.center.z,
        (EntityKind::Ray(s) | EntityKind::XLine(s), EntityKind::Ray(r) | EntityKind::XLine(r)) => r.base.z = s.base.z,
        _ => {}
    }
}

/// Add the offset copy `k` of `src` (on the current layer instead of the source's when
/// `current_layer`), then erase the source when `erase` and its layer is not locked. The copy is
/// at the source's height ([`keep_z`]); a circle's or arc's copy has no thickness, a polyline's
/// keeps it, as AutoCAD 2024 makes them.
fn add_offset(s: &mut Session, src: &Entity, mut k: EntityKind, current_layer: bool, erase: bool) -> Result<Handle> {
    keep_z(&src.kind, &mut k);
    let space = s.space();
    let d = s.doc_mut()?;
    let mut common = src.common.clone();
    if matches!(k, EntityKind::Circle(_) | EntityKind::Arc(_)) {
        common.thickness = 0.0;
    }
    if current_layer {
        common.layer = d.header.str("CLAYER", "0");
    }
    let nh = d.new_handle();
    if let Some(st) = d.space_mut(&space) {
        st.push(Entity { handle: nh, common, kind: k });
    }
    let locked = d.layer(&src.common.layer).is_some_and(|l| l.locked);
    if erase && !locked {
        d.remove_entity(src.handle);
    }
    Ok(nh)
}

/// An OFFSET option prompt opened from "Specify offset distance".
#[derive(Clone, Copy, PartialEq)]
enum OffsetAsk {
    Erase,
    Layer,
}

pub(super) struct OffsetM {
    dist: Option<f64>,
    distance_first: Option<Vec2>,
    through: bool,
    picked: Option<Handle>,
    ask: Option<OffsetAsk>,
    /// Multiple mode: each side point offsets the newest copy again, until Enter.
    multiple: bool,
    /// Undo: the drawing before each offset, with the object picked then.
    undo: OwnUndo<Option<Handle>>,
}

impl OffsetM {
    pub(super) fn new(s: &Session) -> Self {
        let _ = s;
        OffsetM { dist: None, distance_first: None, through: false, picked: None, ask: None, multiple: false, undo: OwnUndo::default() }
    }

    fn set_distance(&mut self, s: &mut Session, distance: f64) -> Result<()> {
        if !(distance.is_finite() && distance > 0.0) {
            return Err(EngineError::Other("Requires a positive distance.".into()));
        }
        if s.doc()?.header.f64("OFFSETDIST", -1.0) != distance {
            s.doc_mut()?.header.set_f64("OFFSETDIST", distance);
        }
        self.dist = Some(distance);
        self.distance_first = None;
        Ok(())
    }
}

/// OFFSET's remembered options: erase the source (OFFSETERASE) and put copies on the current
/// layer instead of the source's (kept in the drawing header beside it).
fn offset_options(s: &Session) -> (bool, bool) {
    s.try_doc().map(|d| (d.header.i64("OFFSETERASE", 0) != 0, d.header.i64("OFFSETLAYER", 0) != 0)).unwrap_or((false, false))
}

impl Interactive for OffsetM {
    fn holds_object(&self) -> bool {
        self.picked.is_some()
    }
    fn holds_point(&self) -> bool {
        self.picked.is_some() || (self.distance_first.is_some() && self.dist.is_none())
    }
    fn name(&self) -> &'static str {
        "OFFSET"
    }
    /// Starts OFFSET, keeping a single preselected offsettable object (issue #1610) so the prompt
    /// sequence goes distance then side instead of asking for the object again; any other
    /// selection is cleared and the object loop asks for it. With PICKFIRST off the selection is
    /// likewise ignored and cleared.
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        // Exactly one offsettable object selected before the command is taken at once, so only the
        // side is asked for; the object loop stays for the ones after it (issue #1610). A multiple
        // selection is left for the select prompt, as AutoCAD does.
        let pre = s.selection();
        if s.settings.pickfirst
            && let [h] = pre[..]
            && s.doc()?.entity(h).is_some_and(|e| offsettable(&e.kind))
        {
            self.picked = Some(h);
            s.set_selection(vec![h]);
        } else {
            s.set_selection(Vec::new());
        }
        let (erase, current) = offset_options(s);
        s.echo(format!(
            "Current settings: Erase source={}  Layer={}  OFFSETGAPTYPE={}",
            if erase { "Yes" } else { "No" },
            if current { "Current" } else { "Source" },
            s.try_doc().map(|d| d.header.i64("OFFSETGAPTYPE", 0)).unwrap_or(0)
        ));
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let (erase, current) = offset_options(s);
        match self.ask {
            Some(OffsetAsk::Erase) => {
                return Prompt::new("Erase source object after offsetting?", Accept::TEXT).kw(&["Yes", "No"]).default(if erase {
                    "Yes"
                } else {
                    "No"
                });
            }
            Some(OffsetAsk::Layer) => {
                return Prompt::new("Enter layer option for offset objects", Accept::TEXT).kw(&["Current", "Source"]).default(if current {
                    "Current"
                } else {
                    "Source"
                });
            }
            None => {}
        }
        let last = s.try_doc().map(|d| d.header.f64("OFFSETDIST", -1.0)).unwrap_or(-1.0);
        if self.dist.is_none()
            && !self.through
            && let Some(base) = self.distance_first
        {
            return Prompt::new("Specify second point", Accept::POINT).base(base);
        }
        match (self.dist.is_some() || self.through, self.picked) {
            (false, _) => Prompt::new("Specify offset distance", Accept::POINT_OR_NUMBER).kw(&["Through", "Erase", "Layer"]).default(if last < 0.0 {
                "Through".to_string()
            } else {
                crate::cmd::inquiry::fmt_d(s, last)
            }),
            (true, None) => Prompt::new("Select object to offset", Accept::POINT).kw(&["Exit", "Undo"]).default("Exit"),
            (true, Some(_)) if self.multiple => {
                let msg = if self.through { "Specify through point" } else { "Specify point on side to offset" };
                Prompt::new(msg, Accept::POINT).kw(&["Exit", "Undo"]).default("next object")
            }
            (true, Some(_)) if self.through => Prompt::new("Specify through point", Accept::POINT).kw(&["Exit", "Multiple", "Undo"]).default("Exit"),
            (true, Some(_)) => Prompt::new("Specify point on side to offset", Accept::POINT).kw(&["Exit", "Multiple", "Undo"]).default("Exit"),
        }
    }
    fn before_input(&mut self, s: &Session) {
        self.undo.enter(s);
    }
    fn after_input(&mut self, s: &Session) {
        self.undo.leave(s);
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if let Some(ask) = self.ask {
            let word = match &i {
                Input::Keyword(k) | Input::Text(k) => k.trim().to_ascii_lowercase(),
                Input::Enter => String::new(),
                _ => return Ok(Step::Continue),
            };
            let (key, yes, no) = match ask {
                OffsetAsk::Erase => ("OFFSETERASE", "y", "n"),
                OffsetAsk::Layer => ("OFFSETLAYER", "c", "s"),
            };
            let v = if word.is_empty() {
                None
            } else if word.starts_with(yes) {
                Some(1)
            } else if word.starts_with(no) {
                Some(0)
            } else {
                return Err(EngineError::Other("Invalid option keyword.".into()));
            };
            if let Some(v) = v {
                s.doc_mut()?.header.set_i64(key, v);
            }
            self.ask = None;
            return Ok(Step::Continue);
        }
        if self.dist.is_none() && !self.through {
            match i {
                Input::Text(t) => {
                    let d = number(&t).ok_or_else(|| EngineError::Other("Requires a positive distance.".into()))?;
                    self.set_distance(s, d)?;
                }
                Input::Point(p) => {
                    if !p.is_finite() {
                        return Err(EngineError::Other("Invalid point.".into()));
                    }
                    match self.distance_first {
                        Some(base) => self.set_distance(s, base.dist(p))?,
                        None => self.distance_first = Some(p),
                    }
                }
                Input::Keyword(k) if k == "Through" => {
                    self.through = true;
                    self.distance_first = None;
                }
                Input::Keyword(k) if k == "Erase" => self.ask = Some(OffsetAsk::Erase),
                Input::Keyword(k) if k == "Layer" => self.ask = Some(OffsetAsk::Layer),
                Input::Enter => {
                    self.distance_first = None;
                    let last = s.doc()?.header.f64("OFFSETDIST", -1.0);
                    if last > 0.0 {
                        self.dist = Some(last);
                    } else {
                        self.through = true;
                    }
                }
                _ => {}
            }
            return Ok(Step::Continue);
        }
        match (self.picked, i) {
            (_, Input::Keyword(k)) if k == "Exit" => {
                s.set_selection(Vec::new());
                Ok(Step::Done)
            }
            (_, Input::Keyword(k)) if k == "Undo" => {
                match self.undo.pop() {
                    Ok((doc, picked)) => {
                        crate::cmd::own_undo::put_back(s, doc)?;
                        self.picked = if self.multiple { picked } else { None };
                        if self.picked.is_none() {
                            self.multiple = false;
                        }
                        s.set_selection(self.picked.into_iter().collect());
                    }
                    Err(why) => s.echo(why),
                }
                Ok(Step::Continue)
            }
            (Some(_), Input::Keyword(k)) if k == "Multiple" => {
                self.multiple = true;
                Ok(Step::Continue)
            }
            (Some(_), Input::Enter) if self.multiple => {
                // <next object>: back to selecting.
                self.multiple = false;
                self.picked = None;
                s.set_selection(Vec::new());
                Ok(Step::Continue)
            }
            (_, Input::Enter) => {
                s.set_selection(Vec::new());
                Ok(Step::Done)
            }
            (None, Input::Point(p)) => {
                let ap = s.pixel_size() * s.settings.pickbox.max(1.0) * 1.5;
                let space = s.space();
                match s.pick_object(&space, p, ap)? {
                    Some(h) => {
                        self.picked = Some(h);
                        s.set_selection(vec![h]);
                    }
                    None => s.echo("*Invalid selection*"),
                }
                Ok(Step::Continue)
            }
            (Some(h), Input::Point(p)) => {
                let e = s.doc()?.entity(h).map(|e| (**e).clone());
                let mut made = None;
                if let Some(e) = e {
                    let dist = match self.dist {
                        Some(d) => d,
                        None => {
                            let polys = crate::select::hit_polylines(s.doc()?, &e, 1e-4);
                            polys
                                .iter()
                                .flat_map(|pl| pl.windows(2).filter_map(|w| Some(Line::new(*w.first()?, *w.get(1)?).dist(p))))
                                .fold(f64::INFINITY, f64::min)
                        }
                    };
                    match offset_kind(&e.kind, dist, p, s.doc()?.header.i64("OFFSETGAPTYPE", 0)) {
                        Some(k) => {
                            let before = s.state()?.doc.clone();
                            let (erase, current) = offset_options(s);
                            made = Some(add_offset(s, &e, k, current, erase)?);
                            self.undo.push(before, Some(h));
                        }
                        None => s.echo("Cannot offset that object."),
                    }
                }
                // Multiple mode carries on from the new copy.
                self.picked = if self.multiple { made.or(self.picked) } else { None };
                s.set_selection(self.picked.into_iter().collect());
                Ok(Step::Continue)
            }
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        if let Some(base) = self.distance_first
            && c.is_finite()
        {
            return vec![line(base, c)];
        }
        let (Some(h), Ok(d)) = (self.picked, s.doc()) else { return Vec::new() };
        let Some(e) = d.entity(h) else { return Vec::new() };
        let dist = match self.dist {
            Some(x) => x,
            None => crate::select::entity_distance(d, e, c, 1e-3),
        };
        offset_kind(&e.kind, dist, c, d.header.i64("OFFSETGAPTYPE", 0)).into_iter().collect()
    }
}
