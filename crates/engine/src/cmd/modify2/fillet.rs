use super::{
    Arc, EntityKind, Handle, LwPolyline, PolyVertex, Result, Session, TanObj, Vec2, arc, ccw_sweep, curve_edits, curves, line, line_circle,
    line_line_infinite, other, push_entity, set_kind,
};
use crate::cmd::helpers::arc_at;
use crate::cmd::inquiry::entity_z;
use crate::cmd::modify::inherit;

// =====================================================================================
// FILLET extensions (arcs, circles, polylines)
// =====================================================================================

/// How a fillet operand is trimmed: the new kind and the arrival direction at the tangent point.
pub(super) fn trim_for_fillet(k: &EntityKind, pick: Vec2, t: Vec2) -> Option<(Option<EntityKind>, Option<Vec2>)> {
    match k {
        EntityKind::Line(l) => {
            let (a, b) = (l.a.xy(), l.b.xy());
            let keep = if (a - t).dot(pick - t) >= (b - t).dot(pick - t) { a } else { b };
            let dir = (t - keep).normalized();
            if dir == Vec2::ZERO {
                return Some((None, None));
            }
            Some((Some(if keep == a { line(a, t) } else { line(t, b) }), Some(dir)))
        }
        EntityKind::Arc(ar) => {
            let g = Arc::new(ar.center.xy(), ar.radius, ar.start, ar.end);
            let ta = g.center.angle_to(t);
            let ccw_tan = (t - g.center).perp().normalized();
            let ap = g.center.angle_to(pick);
            let keep_start_side = if g.contains_angle(ta) {
                // Keep the side of the tangent point that holds the pick.
                cadcraft_geom::angle_in_sweep(ap, g.start, ta)
            } else {
                // Extend the nearer end.
                ccw_sweep(g.end, ta) <= ccw_sweep(ta, g.start)
            };
            if keep_start_side {
                let na = Arc::new(g.center, g.radius, g.start, ta);
                Some((Some(arc(&na)), Some(ccw_tan)))
            } else {
                let na = Arc::new(g.center, g.radius, ta, g.end);
                Some((Some(arc(&na)), Some(-ccw_tan)))
            }
        }
        EntityKind::Circle(_) => Some((None, None)),
        _ => None,
    }
}

/// A fillet inherits the first object's properties but has its own endpoints.
pub(super) fn fillet_properties(first: &cadcraft_doc::Common) -> cadcraft_doc::Common {
    cadcraft_doc::Common { arc_continuation: Default::default(), ..first.clone() }
}

/// The Z of a fillet arc between two trimmed objects: the first one's where the arc touches it,
/// or the second one's when the first has none (a spline).
pub(super) fn touch_z(s: &Session, (h1, t1): (Handle, Vec2), (h2, t2): (Handle, Vec2)) -> Result<f64> {
    let d = s.doc()?;
    let z = |h: Handle, t: Vec2| d.entity(h).and_then(|e| entity_z(e, t));
    Ok(z(h1, t1).or_else(|| z(h2, t2)).unwrap_or(0.0))
}

/// Fillet two curves (lines, arcs, circles; elliptical arcs and splines in `curve_edits`) with
/// radius `r`. Returns the new arc, if any.
pub(crate) fn fillet_curves(s: &mut Session, h1: Handle, p1: Vec2, h2: Handle, p2: Vec2, r: f64) -> Result<Option<Handle>> {
    if curves::is_locked(s, h1) || curves::is_locked(s, h2) {
        return Err(other("The object is on a locked layer."));
    }
    let e1 = curves::entity(s, h1)?;
    let e2 = curves::entity(s, h2)?;
    if [&e1, &e2].iter().any(|e| matches!(e.kind, EntityKind::Ellipse(_) | EntityKind::Spline(_))) {
        return curve_edits::fillet_curvy(s, h1, p1, h2, p2, r, &e1, &e2);
    }
    let unsupported = || other("Fillet works on lines, arcs, circles, elliptical arcs and splines (and polylines with the Polyline option).");
    let o1 = TanObj::from_kind(&e1.kind, p1).filter(|_| matches!(e1.kind, EntityKind::Line(_) | EntityKind::Arc(_) | EntityKind::Circle(_)));
    let o2 = TanObj::from_kind(&e2.kind, p2).filter(|_| matches!(e2.kind, EntityKind::Line(_) | EntityKind::Arc(_) | EntityKind::Circle(_)));
    let (Some(o1), Some(o2)) = (o1, o2) else { return Err(unsupported()) };
    if h1 == h2 {
        return Err(other("Cannot fillet an object to itself."));
    }
    let (t1, t2, fc) = if r <= 1e-12 {
        // Sharp corner: the intersection nearest the picks.
        let hits: Vec<Vec2> = match (o1, o2) {
            (TanObj::Line(a), TanObj::Line(b)) => line_line_infinite(a.a, a.b, b.a, b.b).map(|x| vec![x.0]).unwrap_or_default(),
            (TanObj::Line(l), TanObj::Circle(c)) | (TanObj::Circle(c), TanObj::Line(l)) => line_circle(&l, &c).into_iter().map(|x| x.0).collect(),
            (TanObj::Circle(a), TanObj::Circle(b)) => cadcraft_geom::circle_circle(&a, &b),
        };
        let x = hits
            .into_iter()
            .min_by(|a, b| (a.dist(p1) + a.dist(p2)).total_cmp(&(b.dist(p1) + b.dist(p2))))
            .ok_or_else(|| other("The objects do not intersect."))?;
        (x, x, None)
    } else {
        let c = curves::ttr(o1, p1, o2, p2, r).ok_or_else(|| other("Radius is too large."))?;
        (o1.touch(&c), o2.touch(&c), Some(c))
    };
    let (n1, d1) = trim_for_fillet(&e1.kind, p1, t1).ok_or_else(unsupported)?;
    let (n2, d2) = trim_for_fillet(&e2.kind, p2, t2).ok_or_else(unsupported)?;
    let new_arc = fc.map(|c| {
        let a1 = c.center.angle_to(t1);
        let a2 = c.center.angle_to(t2);
        let ccw1 = (t1 - c.center).perp().normalized();
        let ccw2 = (t2 - c.center).perp().normalized();
        let ccw = match (d1, d2) {
            (Some(d), _) => ccw1.dot(d) > 0.0,
            (None, Some(d)) => ccw2.dot(-d) > 0.0,
            _ => ccw_sweep(a1, a2) <= std::f64::consts::PI,
        };
        if ccw { Arc::new(c.center, c.radius, a1, a2) } else { Arc::new(c.center, c.radius, a2, a1) }
    });
    if let Some(k) = n1 {
        set_kind(s, h1, inherit(&e1.kind, k))?;
    }
    if let Some(k) = n2 {
        set_kind(s, h2, inherit(&e2.kind, k))?;
    }
    match new_arc {
        Some(a) => {
            let z = touch_z(s, (h1, t1), (h2, t2))?;
            let space = s.doc()?.space_of(h1).unwrap_or_else(|| s.space());
            Ok(Some(push_entity(s, &space, fillet_properties(&e1.common), arc_at(&a, z))?))
        }
        None => Ok(None),
    }
}

/// The corner two straight segments run to past the arc between them: where the line from `a` to
/// the arc's start `s` meets the line from the arc's end `e` to `b`. `None` when they are parallel
/// or in line, or meet behind the arc (a slot's round end, a bump in a straight line, a loop).
/// Within half a degree counts as parallel: the sides of a turned slot are never exactly so, and
/// would meet far outside the drawing.
fn corner_past_arc(a: Vec2, s: Vec2, e: Vec2, b: Vec2) -> Option<Vec2> {
    let (d1, d2) = ((s - a).normalized(), (b - e).normalized());
    if d1.cross(d2).abs() < 0.5_f64.to_radians().sin() {
        return None;
    }
    let (x, _, _) = line_line_infinite(a, s, e, b)?;
    let tol = 1e-9 * (1.0 + s.dist(e));
    (x.is_finite() && (x - s).dot(d1) >= -tol && (e - x).dot(d2) >= -tol).then_some(x)
}

/// A corner of a polyline in [`fillet_polyline`]: a vertex, or the point an arc's straight
/// neighbours run to with the arc taken out.
struct PlineCorner {
    p: Vec2,
    /// The vertex, or the start of the arc and its end.
    start: PolyVertex,
    arc_end: Option<PolyVertex>,
    /// The turn a fillet makes here; `None` leaves the corner as it is.
    turn: Option<f64>,
    /// How far from `p` the segments before and after it stop.
    cut: (f64, f64),
}

impl PlineCorner {
    /// Whether this is an arc's corner that a fillet, or radius 0, may still take.
    fn takes_arc(&self) -> bool {
        self.turn.is_some() && self.arc_end.is_some()
    }

    /// How far from `p` the segments stop when the corner is left as it is.
    fn old_cut(&self) -> (f64, f64) {
        self.arc_end.map_or((0.0, 0.0), |e| (self.p.dist(self.start.p), self.p.dist(e.p)))
    }

    /// The least room the corner can end up taking: an arc may yet stay or give way.
    fn least_cut(&self) -> (f64, f64) {
        let old = self.old_cut();
        if self.takes_arc() { (self.cut.0.min(old.0), self.cut.1.min(old.1)) } else { self.cut }
    }

    /// Leave the corner as it is.
    fn keep(&mut self) {
        self.turn = None;
        self.cut = self.old_cut();
    }
}

/// Fillet every corner between two straight segments of a polyline. An arc between two straight
/// segments that run on to a corner gives way to the new fillet, or to the corner itself with
/// radius 0, as when the two segments are picked. Returns the count.
pub(crate) fn fillet_polyline(s: &mut Session, h: Handle, r: f64) -> Result<usize> {
    if curves::is_locked(s, h) {
        return Err(other("The object is on a locked layer."));
    }
    let e = curves::entity(s, h)?;
    let EntityKind::LwPolyline(pl) = &e.kind else { return Err(other("Select a 2D polyline.")) };
    let vs = &pl.vertices;
    let n = vs.len();
    if n < 3 {
        return Ok(0);
    }
    let at = |i: usize| vs.get(i % n).copied().unwrap_or_default();
    // Whether segment i, from vertex i to the next, is straight.
    let straight = |i: usize| at(i).bulge.abs() <= 1e-12;
    // The corner that takes the place of the arc from vertex i to the next.
    let past_arc = |i: usize| {
        let between = pl.closed || (i > 0 && i + 2 < n);
        if !between || straight(i) || !straight(i + n - 1) || !straight(i + 1) {
            return None;
        }
        corner_past_arc(at(i + n - 1).p, at(i).p, at(i + 1).p, at(i + 2).p)
    };
    let mut corners: Vec<PlineCorner> = Vec::with_capacity(n);
    // An arc that closes the polyline takes the first vertex with it, so its corner comes first.
    let wraps = past_arc(n - 1).is_some();
    let (mut i, end) = if wraps { (n - 1, 2 * n - 1) } else { (0, n) };
    while i < end {
        let start = at(i);
        let past = past_arc(i % n);
        let arc_end = past.map(|_| at(i + 1));
        // A vertex at the end of an arc that stays has nothing to fillet.
        let turn = (arc_end.is_some() || (straight(i + n - 1) && straight(i))).then_some(0.0);
        corners.push(PlineCorner { p: past.unwrap_or(start.p), start, arc_end, turn, cut: (0.0, 0.0) });
        i += if arc_end.is_some() { 2 } else { 1 };
    }
    let m = corners.len();
    let points: Vec<Vec2> = corners.iter().map(|c| c.p).collect();
    let point = |i: usize| points.get(i % m).copied().unwrap_or_default();
    for (i, c) in corners.iter_mut().enumerate() {
        let u1 = (point(i + m - 1) - c.p).normalized();
        let u2 = (point(i + 1) - c.p).normalized();
        let half = u1.dot(u2).clamp(-1.0, 1.0).acos() / 2.0;
        let open_end = !pl.closed && (i == 0 || i + 1 == m);
        let no_corner = u1 == Vec2::ZERO || u2 == Vec2::ZERO || half < 1e-9 || (std::f64::consts::FRAC_PI_2 - half).abs() < 1e-9;
        if c.turn.is_none() || open_end || no_corner {
            c.keep();
            continue;
        }
        let d = if r <= 1e-12 { 0.0 } else { r / half.tan() };
        c.turn = Some((-u1).cross(u2).atan2((-u1).dot(u2)));
        c.cut = (d, d);
    }
    // Drop fillets that do not fit their segments. First those that would take an arc's place, which
    // spares the corner beside them; an arc that stays may leave its other neighbour less room than
    // its fillet would have, so the segments beside it are looked at again. Then the corners left,
    // beside the arcs that stay.
    let segments = if pl.closed { m } else { m - 1 };
    let room = |i: usize, after: f64, before: f64| after + before <= point(i).dist(point(i + 1)) + 1e-9;
    let fits =
        |corners: &[PlineCorner], i: usize| room(i, corners.get(i).map_or(0.0, |c| c.cut.1), corners.get((i + 1) % m).map_or(0.0, |c| c.cut.0));
    // The segments before and after corner k.
    let beside = |k: usize| [(k + m - 1) % m, k].into_iter().filter(move |&i| i < segments);
    // An arc stays if its fillet does not fit even beside the least its neighbour can take. Looks at
    // the segments in `queue`, and at those beside each arc that stays.
    let settle = |corners: &mut [PlineCorner], queue: &mut Vec<usize>| {
        while let Some(i) = queue.pop() {
            let j = (i + 1) % m;
            let (Some(a), Some(b)) = (corners.get(i), corners.get(j)) else { continue };
            let stays = [(i, a.takes_arc() && !room(i, a.cut.1, b.least_cut().0)), (j, b.takes_arc() && !room(i, a.least_cut().1, b.cut.0))];
            for (k, stay) in stays {
                if let Some(c) = corners.get_mut(k).filter(|_| stay) {
                    c.keep();
                    queue.extend(beside(k));
                }
            }
        }
    };
    let mut queue: Vec<usize> = (0..segments).collect();
    settle(&mut corners, &mut queue);
    // Then two arcs whose fillets do not fit together both stay, a pair at a time. Keeping arcs makes
    // no new pair of this kind, so one pass finds them all.
    for i in 0..segments {
        let j = (i + 1) % m;
        let takes_arc = |k: usize| corners.get(k).is_some_and(PlineCorner::takes_arc);
        if fits(&corners, i) || !takes_arc(i) || !takes_arc(j) {
            continue;
        }
        for k in [i, j] {
            if let Some(c) = corners.get_mut(k) {
                c.keep();
                queue.extend(beside(k));
            }
        }
        settle(&mut corners, &mut queue);
    }
    for i in 0..segments {
        if fits(&corners, i) {
            continue;
        }
        for k in [i, (i + 1) % m] {
            if let Some(c) = corners.get_mut(k) {
                c.keep();
            }
        }
    }
    let mut out: Vec<PolyVertex> = Vec::with_capacity(n * 2);
    let mut count = 0;
    for (i, c) in corners.iter().enumerate() {
        let last = c.arc_end.unwrap_or(c.start);
        match c.turn {
            Some(turn) if r > 1e-12 => {
                let t1 = c.p + (point(i + m - 1) - c.p).normalized() * c.cut.0;
                let t2 = c.p + (point(i + 1) - c.p).normalized() * c.cut.1;
                out.push(PolyVertex { p: t1, bulge: cadcraft_geom::arc_to_bulge(turn), ..c.start });
                out.push(PolyVertex { p: t2, bulge: 0.0, ..last });
                count += 1;
            }
            Some(_) => {
                out.push(PolyVertex { p: c.p, ..last });
                count += usize::from(c.arc_end.is_some());
            }
            None => {
                out.push(c.start);
                out.extend(c.arc_end);
            }
        }
    }
    if wraps && (r > 1e-12 || corners.first().is_some_and(|c| c.turn.is_none())) {
        // The closing arc stayed or became the fillet: the polyline starts at the end of it, as before.
        out.rotate_left(1);
    }
    set_kind(s, h, EntityKind::LwPolyline(LwPolyline { vertices: out, ..pl.clone() }))?;
    crate::assoc::follow_step(s, &std::collections::HashMap::from([(h, pl.clone())]), false)?;
    Ok(count)
}
