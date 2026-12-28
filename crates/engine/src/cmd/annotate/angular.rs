use super::common::{DimText, add_dim, add_dim_with, assoc_enabled, dim, hex_param, pick_at, segment_at, with_assoc};
use super::{
    Accept, AssocSnap, DimAssoc, DimKind, EntityKind, Handle, Input, Interactive, Prompt, Result, Segment, Session, Step, Value, Vec2, bad, json,
    point_req, targets, v3,
};

/// One leg of a two-line angular dimension: the point the measured angle runs to, the line's other
/// point, and which end of the line the leg is (`None` for a leg on the line's extension).
#[derive(Clone)]
struct Leg {
    far: Vec2,
    near: Vec2,
    snap_far: Option<AssocSnap>,
    snap_near: Option<AssocSnap>,
}

/// The legs of the angle between two lines (a1-a2, b1-b2) meeting at `v`, chosen by the arc location
/// `at`. Each line gives the leg on the side of `v` that `at` is on, measured along that line (the
/// side of the perpendicular to the line through `v`); the arc runs from one leg to the other
/// through `at`. A leg is the end of its line on that side of the vertex, or, when the line has none
/// (the vertex is its end, as in two lines drawn from one point), its extension.
fn sector_legs(v: Vec2, (a1, a2): (Vec2, Vec2), (b1, b2): (Vec2, Vec2), at: Vec2) -> Option<(Leg, Leg)> {
    let cross = |p: Vec2, q: Vec2| p.x * q.y - p.y * q.x;
    let (d1, d2, u) = ((a2 - a1).normalized(), (b2 - b1).normalized(), at - v);
    let on_line = |d: Vec2| cross(u.normalized(), d).abs() < 1e-9;
    // Coordinates so large that the end of an extension leg cannot be put off the vertex in its own
    // direction (see `leg`): the far-end selection applies.
    let scale = v.x.abs().max(v.y.abs()).max(at.x.abs()).max(at.y.abs());
    let step = scale * f64::EPSILON * 1e6;
    let too_coarse = step > u.len() * 0.05;
    if cross(d1, d2).abs() < 1e-12 || u.len() < 1e-12 || too_coarse || on_line(d1) || on_line(d2) {
        return None;
    }
    let ray = |d: Vec2| if u.dot(d) < 0.0 { -d } else { d };
    // The direction in which a line is drawn from the vertex: the line lies on one side of `v` (it starts at `v`, or `v` is
    // on its extension), so it has one drawn direction, towards its farther end.
    let drawn = |p: Vec2, q: Vec2| -> Option<Vec2> {
        let (sp, sq) = (p - v, q - v);
        let far = if sp.len() >= sq.len() { sp } else { sq };
        (sp.dot(sq) >= 0.0 && far.len() > 1e-9).then(|| far.normalized())
    };
    // `at` between the two drawn directions (inside the angle as drawn, which is under 180°): the legs are those ends,
    // whichever side of the perpendicular through the vertex `at` is on. Elsewhere each line gives the leg on the side of `at`.
    let rays = match (drawn(a1, a2), drawn(b1, b2)) {
        (Some(r1), Some(r2)) => {
            let wedge = cross(r1, r2);
            let inside = wedge.abs() > 1e-12 && cross(r1, u) * wedge > 0.0 && cross(u, r2) * wedge > 0.0;
            if inside { (r1, r2) } else { (ray(d1), ray(d2)) }
        }
        _ => (ray(d1), ray(d2)),
    };
    let leg = |p: Vec2, q: Vec2, ray: Vec2| -> Option<Leg> {
        let side = |x: Vec2| (x - v).dot(ray);
        let (far, near, snap_far, snap_near) =
            if side(p) >= side(q) { (p, q, AssocSnap::Start, AssocSnap::End) } else { (q, p, AssocSnap::End, AssocSnap::Start) };
        if side(far) > 1e-9 {
            Some(Leg { far, near, snap_far: Some(snap_far), snap_near: Some(snap_near) })
        } else {
            // Nothing of the line lies on this side: the leg is its extension, out to the arc. The
            // renderer draws the extension line from the leg's end to the arc, so the end sits just
            // off the vertex and the extension line runs the whole way.
            // At large coordinates a millimetre fraction rounds away, so the offset is at least a million
            // steps of their precision. The rounded point must still lie in the line's direction and well
            // short of the arc's radius, or the far-end selection applies.
            let off = (u.len() * 1e-3).max(step);
            let end = v + ray * off;
            let dir = (end - v).normalized();
            if (end - v).len() > u.len() * 0.05 || dir.dot(ray) <= 0.0 || cross(dir, ray).abs() > 1e-6 {
                return None;
            }
            Some(Leg { far: end, near: far, snap_far: None, snap_near: Some(snap_far) })
        }
    };
    Some((leg(a1, a2, rays.0)?, leg(b1, b2, rays.1)?))
}

/// Two-line angular dimension (type 2) between two lines, attached to them.
fn angular_from_lines(s: &Session, h1: Handle, h2: Handle, at: Vec2) -> Option<EntityKind> {
    let d = s.doc().ok()?;
    let line = |h: Handle| match &d.entity(h)?.kind {
        EntityKind::Line(l) => Some((l.a.xy(), l.b.xy())),
        _ => None,
    };
    let ((a1, a2), (b1, b2)) = (line(h1)?, line(h2)?);
    let (v, _, _) = cadcraft_geom::line_line_infinite(a1, a2, b1, b2)?;
    let (l1, l2) = match sector_legs(v, (a1, a2), (b1, b2), at) {
        Some(legs) => legs,
        None => {
            // `at` on a line or at the vertex, or too far out for the legs: the leg end on the side of `at`,
            // else the farther end, as before.
            let pick = |p: Vec2, q: Vec2| {
                let (dir, other) = if (p - v).len() > (q - v).len() { (p, q) } else { (q, p) };
                let side = |x: Vec2| (x - v).normalized().dot((at - v).normalized());
                let (far, near) = if side(other) > side(dir) && other.dist(v) > 1e-9 { (other, dir) } else { (dir, other) };
                let (sf, sn) = if far == p { (AssocSnap::Start, AssocSnap::End) } else { (AssocSnap::End, AssocSnap::Start) };
                Leg { far, near, snap_far: Some(sf), snap_near: Some(sn) }
            };
            (pick(a1, a2), pick(b1, b2))
        }
    };
    // A two-line angular dimension (type 2): line 1 is p13 -> p14, line 2 is defpt -> p15, p16 is on the arc.
    // The leg end goes last in each pair, so the renderer measures between p14 and p15.
    let mut k = dim(s, DimKind::Angular, l2.near, l1.near, l1.far, l2.far, "");
    if let EntityKind::Dimension(d) = &mut k {
        d.p16 = v3(at);
    }
    let mut assoc = Vec::new();
    if assoc_enabled(s) {
        let mut tie = |first: &str, second: &str, h: Handle, l: &Leg| {
            if let (Some(near), Some(far)) = (l.snap_near.clone(), l.snap_far.clone()) {
                assoc.push(DimAssoc { point: first.into(), handle: h, snap: near });
                assoc.push(DimAssoc { point: second.into(), handle: h, snap: far });
            }
        };
        tie("p13", "p14", h1, &l1);
        tie("defpt", "p15", h2, &l2);
    }
    Some(with_assoc(k, assoc))
}

pub(super) fn run_angular(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(ls) = p.get("lines").and_then(Value::as_array) {
        let hs: Vec<Handle> = ls.iter().filter_map(|v| v.as_str().and_then(Handle::parse_hex).or_else(|| v.as_u64().map(Handle))).collect();
        let (Some(h1), Some(h2)) = (hs.first(), hs.get(1)) else { return Err(bad("dimangular", "`lines` needs two line handles")) };
        let at = point_req("dimangular", p, "at")?;
        let k = angular_from_lines(s, *h1, *h2, at).ok_or_else(|| bad("dimangular", "objects must be two non-parallel lines"))?;
        return Ok(json!({ "handle": add_two_line_angular(s, k)?.hex() }));
    }
    if let Some(h) = hex_param(p, "arc") {
        let at = point_req("dimangular", p, "at")?;
        let a = match s.doc()?.entity(h).map(|e| e.kind.clone()) {
            Some(EntityKind::Arc(a)) => a,
            _ => return Err(bad("dimangular", "object is not an arc")),
        };
        let g = cadcraft_geom::Arc::new(a.center.xy(), a.radius, a.start, a.end);
        let k = dim(s, DimKind::Angular3P, at, g.start_point(), g.end_point(), g.center, "");
        return Ok(json!({ "handle": add_dim(s, k)?.hex() }));
    }
    let v = point_req("dimangular", p, "vertex")?;
    let a = point_req("dimangular", p, "p1")?;
    let b = point_req("dimangular", p, "p2")?;
    let at = point_req("dimangular", p, "at")?;
    if v.near(a, 1e-12) || v.near(b, 1e-12) {
        return Err(bad("dimangular", "`p1` and `p2` must differ from `vertex`"));
    }
    let k = dim(s, DimKind::Angular3P, at, a, b, v, "");
    Ok(json!({ "handle": add_dim(s, k)?.hex() }))
}

pub(super) fn run_arclen(s: &mut Session, p: &Value) -> Result<Value> {
    let h = targets(s, p)?.first().copied().ok_or_else(|| bad("dimarc", "`handle` of an arc is required"))?;
    let at = point_req("dimarc", p, "at")?;
    let a = match s.doc()?.entity(h).map(|e| e.kind.clone()) {
        Some(EntityKind::Arc(a)) => a,
        _ => return Err(bad("dimarc", "object is not an arc")),
    };
    let ga = cadcraft_geom::Arc::new(a.center.xy(), a.radius, a.start, a.end);
    let k = dim(s, DimKind::ArcLength, at, ga.start_point(), ga.end_point(), ga.center, "");
    Ok(json!({ "handle": add_dim(s, k)?.hex() }))
}

#[derive(Default)]
pub(super) struct AngularM {
    handles: Vec<Handle>,
    first: Option<(Vec2, Vec2)>,
    second: Option<(Vec2, Vec2)>,
    vertex_mode: Vec<Vec2>,
    vertex: bool,
    arc: Option<(Vec2, Vec2, Vec2)>,
    text: DimText,
    /// Quadrant: a point inside the angle to measure; the arc location then only sets the radius.
    quadrant: Option<Vec2>,
    asking_quadrant: bool,
}

impl AngularM {
    /// (vertex, p1, p2) of the angle being dimensioned.
    fn geometry(&self) -> Option<(Vec2, Vec2, Vec2)> {
        if let Some(a) = self.arc {
            return Some(a);
        }
        if let [v, a, b] = self.vertex_mode.as_slice() {
            return Some((*v, *a, *b));
        }
        let ((a1, a2), (b1, b2)) = (self.first?, self.second?);
        let (v, _, _) = cadcraft_geom::line_line_infinite(a1, a2, b1, b2)?;
        let far = |p: Vec2, q: Vec2| if p.dist(v) > q.dist(v) { p } else { q };
        Some((v, far(a1, a2), far(b1, b2)))
    }
    /// The arc location `at`, turned into the locked quadrant (same radius) when one is set.
    fn located(&self, v: Vec2, at: Vec2) -> Vec2 {
        match self.quadrant {
            Some(q) if q.dist(v) > 1e-12 && at.dist(v) > 1e-12 => v + (q - v).normalized() * at.dist(v),
            _ => at,
        }
    }
}

impl Interactive for AngularM {
    fn name(&self) -> &'static str {
        "DIMANGULAR"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if let Some(p) = self.text.prompt() {
            return p;
        }
        if self.asking_quadrant {
            return Prompt::new("Specify quadrant", Accept::POINT);
        }
        if self.geometry().is_some() {
            return Prompt::new("Specify dimension arc line location", Accept::POINT).kw(&["Mtext", "Text", "Angle", "Quadrant"]);
        }
        if self.vertex {
            return Prompt::new(
                ["Specify angle vertex", "Specify first angle endpoint", "Specify second angle endpoint"]
                    .get(self.vertex_mode.len())
                    .copied()
                    .unwrap_or(""),
                Accept::POINT,
            );
        }
        match self.first {
            None => Prompt::new("Select arc, circle, line", Accept::POINT).default("specify vertex"),
            Some(_) => Prompt::new("Select second line", Accept::POINT),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if self.text.answer(s, &i) {
            return Ok(Step::Continue);
        }
        if self.asking_quadrant {
            if let Input::Point(q) = i {
                self.quadrant = Some(q);
            }
            self.asking_quadrant = false;
            return Ok(Step::Continue);
        }
        if let Some((v, a, b)) = self.geometry() {
            return match i {
                Input::Point(at) => {
                    let at = self.located(v, at);
                    let k = match (self.handles.as_slice(), self.arc) {
                        ([h1, h2], None) => angular_from_lines(s, *h1, *h2, at),
                        _ => None,
                    };
                    let k = k.unwrap_or_else(|| dim(s, DimKind::Angular3P, at, a, b, v, ""));
                    add_two_line_angular(s, self.text.apply(k))?;
                    Ok(Step::Done)
                }
                Input::Keyword(k) => {
                    if k == "Quadrant" {
                        self.asking_quadrant = true;
                    } else {
                        self.text.keyword(&k);
                    }
                    Ok(Step::Continue)
                }
                Input::Enter => Ok(Step::Cancel),
                _ => Ok(Step::Continue),
            };
        }
        if self.vertex {
            match i {
                Input::Point(p) => self.vertex_mode.push(p),
                Input::Enter => return Ok(Step::Cancel),
                _ => {}
            }
            return Ok(Step::Continue);
        }
        match i {
            Input::Enter if self.first.is_none() => {
                self.vertex = true;
                Ok(Step::Continue)
            }
            Input::Point(p) => {
                let Some(h) = pick_at(s, p) else {
                    s.echo("*Invalid selection*");
                    return Ok(Step::Continue);
                };
                let circle = s
                    .doc()?
                    .entity(h)
                    .and_then(|e| if let EntityKind::Circle(c) = &e.kind { Some(cadcraft_geom::Circle::new(c.center.xy(), c.radius)) } else { None });
                if let Some(g) = circle.filter(|_| self.first.is_none()) {
                    // The center is the vertex and the pick the first endpoint; ask for the second.
                    self.vertex = true;
                    self.vertex_mode = vec![g.center, g.closest(p)];
                    return Ok(Step::Continue);
                }
                match segment_at(s, h, p) {
                    Some(Segment::Arc { arc: g, .. }) if self.first.is_none() => {
                        self.arc = Some((g.center, g.start_point(), g.end_point()));
                    }
                    Some(Segment::Line(l)) => {
                        self.handles.push(h);
                        let seg = (l.a, l.b);
                        if self.first.is_none() {
                            self.first = Some(seg);
                        } else {
                            self.second = Some(seg);
                        }
                    }
                    _ => s.echo("Select an arc, circle or line."),
                }
                Ok(Step::Continue)
            }
            Input::Enter => Ok(Step::Cancel),
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        // Between two lines the preview is the same angle the dimension will measure: the one that
        // holds the cursor, not always the one between the far ends.
        self.geometry()
            .map(|(v, a, b)| {
                let at = self.located(v, c);
                let k = match (self.handles.as_slice(), self.arc) {
                    ([h1, h2], None) => angular_from_lines(s, *h1, *h2, at),
                    _ => None,
                };
                vec![self.text.apply(k.unwrap_or_else(|| dim(s, DimKind::Angular3P, at, a, b, v, "")))]
            })
            .unwrap_or_default()
    }
}

#[derive(Default)]
pub(super) struct ArcLenM {
    arc: Option<cadcraft_geom::Arc>,
    text: DimText,
    /// Partial: the points picked so far on the arc (`None` when not choosing a part).
    partial: Option<Vec<Vec2>>,
}

/// The part of `arc` between the points nearest `p` and `q` (in the arc's direction).
fn arc_part(arc: &cadcraft_geom::Arc, p: Vec2, q: Vec2) -> Option<cadcraft_geom::Arc> {
    let sweep = arc.sweep();
    // Offset along the arc from its start, clamped to the nearer end when the point is off the arc.
    let along = |x: Vec2| {
        let t = cadcraft_geom::ccw_sweep(arc.start, arc.center.angle_to(x));
        if t <= sweep {
            t
        } else if t - sweep < std::f64::consts::TAU - t {
            sweep
        } else {
            0.0
        }
    };
    let (t1, t2) = (along(p), along(q));
    let (lo, hi) = (t1.min(t2), t1.max(t2));
    (hi - lo > 1e-9).then(|| cadcraft_geom::Arc::new(arc.center, arc.radius, arc.start + lo, arc.start + hi))
}

impl Interactive for ArcLenM {
    fn name(&self) -> &'static str {
        "DIMARC"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if let Some(p) = self.text.prompt() {
            return p;
        }
        if let Some(picked) = &self.partial {
            return match picked.first() {
                None => Prompt::new("Specify first point for arc length dimension", Accept::POINT),
                Some(&f) => Prompt::new("Specify second point for arc length dimension", Accept::POINT).base(f),
            };
        }
        match self.arc {
            None => Prompt::new("Select arc or polyline arc segment", Accept::POINT),
            Some(_) => Prompt::new("Specify arc length dimension location", Accept::POINT).kw(&["Mtext", "Text", "Angle", "Partial"]),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if self.text.answer(s, &i) {
            return Ok(Step::Continue);
        }
        if let Some(picked) = self.partial.take() {
            match (i, picked.first().copied(), self.arc) {
                (Input::Point(p), None, _) => self.partial = Some(vec![p]),
                (Input::Point(q), Some(p), Some(g)) => match arc_part(&g, p, q) {
                    Some(part) => self.arc = Some(part),
                    None => s.echo("The two points must be different."),
                },
                (Input::Enter, ..) => {}
                _ => self.partial = Some(picked),
            }
            return Ok(Step::Continue);
        }
        match (self.arc, i) {
            (None, Input::Point(p)) => {
                if let Some(EntityKind::Arc(a)) = pick_at(s, p).and_then(|h| s.doc().ok()?.entity(h).map(|e| e.kind.clone())) {
                    self.arc = Some(cadcraft_geom::Arc::new(a.center.xy(), a.radius, a.start, a.end));
                } else {
                    s.echo("Select an arc.");
                }
                Ok(Step::Continue)
            }
            (Some(g), Input::Point(at)) => {
                add_dim(s, self.text.apply(dim(s, DimKind::ArcLength, at, g.start_point(), g.end_point(), g.center, "")))?;
                Ok(Step::Done)
            }
            (Some(_), Input::Keyword(k)) => {
                if k == "Partial" {
                    self.partial = Some(Vec::new());
                } else {
                    self.text.keyword(&k);
                }
                Ok(Step::Continue)
            }
            (_, Input::Enter) => Ok(Step::Cancel),
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        if self.partial.is_some() {
            return Vec::new();
        }
        self.arc.map(|g| vec![self.text.apply(dim(s, DimKind::ArcLength, c, g.start_point(), g.end_point(), g.center, ""))]).unwrap_or_default()
    }
}

/// Add a two-line angular dimension with the associations `angular_from_lines` chose. A leg on a
/// line's extension is not tied to the line; the dimension must not be re-associated from its
/// definition points, or those (synthetic) points could attach to a nearby real endpoint.
fn add_two_line_angular(s: &mut Session, k: EntityKind) -> Result<Handle> {
    let from_lines = matches!(&k, EntityKind::Dimension(d) if matches!(d.kind, DimKind::Angular));
    add_dim_with(s, k, !from_lines)
}
