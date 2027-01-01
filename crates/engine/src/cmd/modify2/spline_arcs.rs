//! The polyline of arcs PEDIT and SPLINEDIT turn a spline into with PLINECONVERTMODE 1.
//!
//! Each piece of the curve becomes a pair of arcs that meets the curve's tangents at both ends, so
//! the polyline is smooth where the curve is and keeps its corners. A piece that strays too far
//! from its arcs is cut in two.

use cadcraft_geom::{Bounds2, PreparedSpline};

use super::{Line, LwPolyline, MAX_GEN, PolyVertex, Polyline, Session, Spline, Vec2};

/// Points compared with the arcs in each knot span of a piece (in the whole piece when it lies
/// inside one span).
const CHECKS: usize = 16;

/// The largest bulge of one arc, a little over a quarter turn. With no long way round, arcs that
/// are near every point of a piece have no part far from it either.
const MAX_BULGE: f64 = 0.5;

/// Whether PLINECONVERTMODE asks for arcs.
pub(super) fn wanted(s: &Session) -> bool {
    s.doc().is_ok_and(|d| d.header.i64("PLINECONVERTMODE", 0) == 1)
}

/// A point of the curve where pieces meet, with the unit tangents on both sides: the same one
/// unless the curve has a corner there.
#[derive(Clone, Copy)]
struct Node {
    t: f64,
    p: Vec2,
    before: Vec2,
    after: Vec2,
}

impl Node {
    fn is_corner(&self) -> bool {
        self.before != self.after
    }
}

struct Curve {
    sp: PreparedSpline,
    lo: f64,
    /// Length of the parameter range.
    span: f64,
    /// Diagonal of the control points' box.
    size: f64,
}

/// The spline as a polyline of arcs, no further from the curve than the polyline of `lines`
/// straight segments over equal parameter steps, which mode 0 makes. `None` for a spline that is
/// invalid, has no length or needs too many arcs.
pub(super) fn arcs(sp: &Spline, lines: usize) -> Option<LwPolyline> {
    let (lo, hi) = sp.domain();
    let hull = Bounds2::from_points(sp.control.iter().copied());
    let curve = Curve { sp: PreparedSpline::new(sp)?, lo, span: hi - lo, size: hull.min.dist(hull.max) };
    let tol = curve.tolerance(lines);
    let mut knots: Vec<f64> = sp.knots.iter().copied().filter(|k| *k > lo && *k < hi).collect();
    knots.dedup();
    let nodes: Vec<Node> = knots.into_iter().map(|t| curve.node(t)).collect();
    let end = curve.node(hi);

    let mut out: Vec<PolyVertex> = Vec::new();
    let mut todo = vec![(curve.node(lo), end, nodes.as_slice())];
    while let Some((a, b, inner)) = todo.pop() {
        if out.len() + todo.len() > MAX_GEN {
            return None;
        }
        // Corners are cut first, then a piece its arcs don't follow is cut in the middle.
        let cut = match inner.iter().position(Node::is_corner) {
            Some(i) => i,
            None => {
                if let Some(pair) = curve.arc_pair(&a, &b, inner, tol) {
                    out.extend(pair);
                    continue;
                }
                inner.len() / 2
            }
        };
        if let Some(m) = inner.get(cut).copied() {
            todo.push((m, b, &inner[cut + 1..]));
            todo.push((a, m, &inner[..cut]));
            continue;
        }
        let t = f64::midpoint(a.t, b.t);
        if b.t - a.t > 1e-9 * curve.span && t > a.t && t < b.t {
            let m = curve.node(t);
            todo.push((m, b, inner));
            todo.push((a, m, inner));
        } else if !curve.same(a.p, b.p) {
            // Too short to cut: a jump of the curve, or the tip of a cusp.
            out.push(PolyVertex::new(a.p));
        }
    }
    let start = out.first()?.p;
    if !(sp.closed && out.len() > 1 && curve.same(start, end.p)) {
        out.push(PolyVertex::new(end.p));
    }
    Some(LwPolyline { vertices: out, closed: sp.closed, const_width: 0.0, elevation: 0.0, plinegen: false })
}

impl Curve {
    fn same(&self, a: Vec2, b: Vec2) -> bool {
        a.near(b, 1e-9 * self.size)
    }

    /// Half the largest gap between the curve and its `lines` straight segments. The other half is
    /// a margin for the parts of the curve between the points compared. At least a ten-millionth
    /// of the curve's size, as a straight spline has no gap at all.
    fn tolerance(&self, lines: usize) -> f64 {
        let at = |i: usize, part: f64| self.sp.eval(self.lo + self.span * (i as f64 + part) / lines as f64);
        let gap = |i: usize| {
            let chord = Line::new(at(i, 0.0), at(i, 1.0));
            [0.25, 0.5, 0.75].into_iter().map(|part| chord.dist(at(i, part))).fold(0.0, f64::max)
        };
        ((0..lines).map(gap).fold(0.0, f64::max) / 2.0).max(1e-7 * self.size)
    }

    fn node(&self, t: f64) -> Node {
        let (before, after) = (self.direction(t, -1.0), self.direction(t, 1.0));
        let smooth = before.cross(after).abs() < 1e-5 && before.dot(after) > 0.0;
        Node { t, p: self.sp.eval(t), before: if smooth { after } else { before }, after }
    }

    /// The unit tangent just before `t` (`side` -1) or just after it (`side` 1). Where the
    /// derivative vanishes, as at coincident control points, it is taken a little further along;
    /// zero when it vanishes there too.
    fn direction(&self, t: f64, side: f64) -> Vec2 {
        // The derivative at a knot is the one of the span after it.
        let t = if side < 0.0 { t.next_down() } else { t };
        [0.0, 1e-6, 1e-3]
            .into_iter()
            .map(|step| self.sp.derivative(t + side * step * self.span))
            .find(|d| d.len() * self.span > 1e-9 * self.size)
            .map_or(Vec2::ZERO, |d| d / d.len())
    }

    /// The vertices, without the end point, of the pair of arcs from `a` to `b`. `None` when the
    /// curve between them, with the knots `inner`, is further than `tol` from the arcs.
    fn arc_pair(&self, a: &Node, b: &Node, inner: &[Node], tol: f64) -> Option<Vec<PolyVertex>> {
        let (joint, b1, b2) = super::pedit::biarc(a.p, a.after, b.p, b.before);
        if b1.is_nan() || b2.is_nan() || b1.abs().max(b2.abs()) > MAX_BULGE {
            return None;
        }
        let mut vertices = if b1.abs().max(b2.abs()) < 1e-9 {
            vec![PolyVertex::new(a.p)]
        } else if self.same(joint, a.p) {
            vec![PolyVertex::with_bulge(a.p, b2)]
        } else if self.same(joint, b.p) {
            vec![PolyVertex::with_bulge(a.p, b1)]
        } else {
            vec![PolyVertex::with_bulge(a.p, b1), PolyVertex::with_bulge(joint, b2)]
        };
        vertices.push(PolyVertex::new(b.p));
        let mut path = Polyline { vertices, closed: false };
        let mut from = a.t;
        for to in inner.iter().map(|n| n.t).chain([b.t]) {
            for i in 1..=CHECKS {
                let q = self.sp.eval(from + (to - from) * i as f64 / CHECKS as f64);
                if path.closest(q).is_none_or(|p| !p.near(q, tol)) {
                    return None;
                }
            }
            from = to;
        }
        path.vertices.pop();
        Some(path.vertices)
    }
}
