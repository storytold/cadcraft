//! Exact closest-point, root-isolated curve/line/circle/arc intersection, and rational Bézier
//! spline-spline intersection solvers for NURBS [`Spline`] curves.

use crate::{Arc, Bounds2, Circle, Line, Segment, Spline, Vec2};

const MAX_CLOSEST_SAMPLES: usize = 2048;
/// Most Bézier pieces one closest-point search looks at to find a dip that lies between its samples;
/// past that it keeps the point found.
const MAX_CLOSEST_NODES: usize = 4096;
/// Maximum subdivision tree nodes inspected per [`Spline::intersect_spline`] query.
/// When a pathological pair exceeds this cap, already-found distinct intersections are returned.
const MAX_SUBDIV_NODES: usize = 8192;
/// Maximum pairs of spans whose boxes one spline-spline query compares before it goes on with those
/// found so far: spans level in X but apart in Y are compared too, and are not nodes.
const MAX_PAIR_TESTS: usize = 1 << 18;
/// Maximum distinct intersections returned by a single spline intersection query.
const MAX_INTERSECTIONS: usize = 256;
/// What the root searches of one leaf cost, in nodes.
const LEAF_WORK: usize = 64;

/// Takes `n` from the `work` left to a query, or all of it when that is less; whether it was there.
fn spend(work: &mut usize, n: usize) -> bool {
    let enough = n <= *work;
    *work = work.saturating_sub(n);
    enough
}

fn is_finite_spline(sp: &Spline) -> bool {
    if !sp.is_valid() {
        return false;
    }
    let (lo, hi) = sp.domain();
    lo.is_finite()
        && hi.is_finite()
        && hi > lo
        && sp.control.iter().all(|c| c.is_finite())
        && sp.knots.iter().all(|k| k.is_finite())
        // Weights past the last control point are never read.
        && sp.weights.iter().take(sp.control.len()).all(|w| w.is_finite())
}

fn spline_scale(sp: &Spline) -> f64 {
    let bb = Bounds2::from_points(sp.control.iter().copied());
    bb.min.dist(bb.max).max(1e-12)
}

/// How far past the end of an edge of size `size`, with an end at `end`, a point still counts as on
/// the edge: a billionth of the edge, plus the rounding of points on a curve of size `scale`.
fn end_slack(size: f64, end: Vec2, scale: f64) -> f64 {
    1e-9 * size + 64.0 * f64::EPSILON * scale.max(end.x.abs()).max(end.y.abs())
}

#[derive(Clone, Copy)]
struct Hom2 {
    x: f64,
    y: f64,
    w: f64,
}

impl Hom2 {
    fn lerp(a: Self, b: Self, alpha: f64) -> Self {
        let beta = 1.0 - alpha;
        Self { x: beta * a.x + alpha * b.x, y: beta * a.y + alpha * b.y, w: beta * a.w + alpha * b.w }
    }

    fn project(self) -> Vec2 {
        Vec2::new(self.x / self.w, self.y / self.w)
    }
}

/// One exact rational Bézier span extracted from a NURBS spline via Boehm knot insertion.
#[derive(Clone)]
struct RatBezier {
    hom: Vec<Hom2>,
    ctrl: Vec<Vec2>,
    u0: f64,
    u1: f64,
    positive_w: bool,
    bb: Bounds2,
}

impl RatBezier {
    fn from_hom(hom: Vec<Hom2>, u0: f64, u1: f64, positive_w: bool, bb: Bounds2) -> Self {
        let ctrl = if positive_w { hom.iter().map(|h| h.project()).collect() } else { Vec::new() };
        Self { hom, ctrl, u0, u1, positive_w, bb }
    }

    /// Exact homogeneous de Casteljau midpoint split over `[u0, u1]`.
    fn split_mid(&self) -> (Self, Self) {
        let n = self.hom.len();
        let mut work = self.hom.clone();
        let mut left = Vec::with_capacity(n);
        let mut right = vec![Hom2 { x: 0.0, y: 0.0, w: 1.0 }; n];
        for level in 0..n {
            if let Some(&first) = work.first() {
                left.push(first);
            }
            if let Some(&last) = work.last()
                && let Some(slot) = right.get_mut(n - 1 - level)
            {
                *slot = last;
            }
            for i in 0..work.len().saturating_sub(1) {
                work[i] = Hom2 { x: 0.5 * (work[i].x + work[i + 1].x), y: 0.5 * (work[i].y + work[i + 1].y), w: 0.5 * (work[i].w + work[i + 1].w) };
            }
            work.pop();
        }
        let um = 0.5 * (self.u0 + self.u1);
        let l_pos = self.positive_w && left.iter().all(|h| h.w > 1e-15 && h.x.is_finite() && h.y.is_finite() && h.w.is_finite());
        let r_pos = self.positive_w && right.iter().all(|h| h.w > 1e-15 && h.x.is_finite() && h.y.is_finite() && h.w.is_finite());
        let l_ctrl: Vec<Vec2> = if l_pos { left.iter().map(|h| h.project()).collect() } else { Vec::new() };
        let r_ctrl: Vec<Vec2> = if r_pos { right.iter().map(|h| h.project()).collect() } else { Vec::new() };
        let l_bb = if l_pos { Bounds2::from_points(l_ctrl.iter().copied()) } else { self.bb };
        let r_bb = if r_pos { Bounds2::from_points(r_ctrl.iter().copied()) } else { self.bb };
        (
            Self { hom: left, ctrl: l_ctrl, u0: self.u0, u1: um, positive_w: l_pos, bb: l_bb },
            Self { hom: right, ctrl: r_ctrl, u0: um, u1: self.u1, positive_w: r_pos, bb: r_bb },
        )
    }
}

fn non_positive_span_bounds(sp: &Spline, lo: f64, hi: f64, u0: f64, u1: f64, scale: f64) -> Bounds2 {
    let steps = (sp.degree * 2 + 6).max(10);
    let steps_f = f64::from(u32::try_from(steps).unwrap_or(10));
    let mut pts = Vec::with_capacity(steps + 1);
    let mut b = Bounds2::EMPTY;
    for i in 0..=steps {
        let k = f64::from(u32::try_from(i).unwrap_or(0)) / steps_f;
        let pt = sp.eval_valid(u0 + (u1 - u0) * k, lo, hi);
        if pt.is_finite() {
            b.add(pt);
            pts.push(pt);
        }
    }
    let max_step = pts.windows(2).filter_map(|w| Some(w.first()?.dist(*w.get(1)?))).fold(0.0_f64, f64::max);
    b.expand(max_step.max(scale * 1e-3))
}

fn insert_knot_local(pw: &[Hom2], lk: &mut Vec<f64>, p: usize, s: usize, u: f64) -> Vec<Hom2> {
    let start = s + 1 - p;
    let mut next = Vec::with_capacity(pw.len() + 1);
    next.extend_from_slice(pw.get(..start).unwrap_or(&[]));
    for i in start..=s {
        let k_left = lk.get(i).copied().unwrap_or(u);
        let k_right = lk.get(i + p).copied().unwrap_or(u);
        let denom = k_right - k_left;
        let alpha = if denom > 0.0 { (u - k_left) / denom } else { 0.0 };
        if let (Some(&a), Some(&b)) = (pw.get(i - 1), pw.get(i)) {
            next.push(Hom2::lerp(a, b, alpha));
        }
    }
    next.extend_from_slice(pw.get(s..).unwrap_or(&[]));
    lk.insert(s + 1, u);
    next
}

fn extract_span_bezier(sp: &Spline, lo: f64, hi: f64, scale: f64, span_j: usize, u0: f64, u1: f64) -> Option<RatBezier> {
    let p = sp.degree;
    let mut lk = sp.knots.get(span_j..=span_j + 2 * p + 1)?.to_vec();
    let mut pw = Vec::with_capacity(p + 1);
    for i in span_j..=span_j + p {
        let pt = *sp.control.get(i)?;
        let w = if sp.weights.is_empty() { 1.0 } else { sp.weights.get(i).copied().unwrap_or(1.0) };
        pw.push(Hom2 { x: pt.x * w, y: pt.y * w, w });
    }
    let mut s = p;
    let mut m0 = 0usize;
    while m0 < p && lk.get(s - m0).copied() == Some(u0) {
        m0 += 1;
    }
    for _ in 0..(p - m0) {
        pw = insert_knot_local(&pw, &mut lk, p, s, u0);
        s += 1;
    }
    let mut m1 = 0usize;
    while m1 < p && lk.get(s + 1 + m1).copied() == Some(u1) {
        m1 += 1;
    }
    for _ in 0..(p - m1) {
        pw = insert_knot_local(&pw, &mut lk, p, s, u1);
    }

    let bez = pw.get(s - p..=s)?.to_vec();
    let positive_w = bez.iter().all(|h| h.w > 1e-15 && h.x.is_finite() && h.y.is_finite() && h.w.is_finite());
    if positive_w {
        let ctrl: Vec<Vec2> = bez.iter().map(|h| h.project()).collect();
        let bb = Bounds2::from_points(ctrl.iter().copied());
        Some(RatBezier { hom: bez, ctrl, u0, u1, positive_w: true, bb })
    } else {
        let bb = non_positive_span_bounds(sp, lo, hi, u0, u1, scale);
        Some(RatBezier::from_hom(bez, u0, u1, false, bb))
    }
}

/// With weights of one sign, increasing the parameter shifts the basis
/// weights towards later controls. The tangent is a nonnegative combination
/// of the control edges. Within a common 90° cone they cannot double back.
fn forward_edges(points: &[Vec2]) -> bool {
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else { return false };
    if first == last {
        return points.iter().all(|p| *p == first);
    }
    let chord = last - first;
    let axis = chord / chord.len();
    points.windows(2).all(|pair| {
        let edge = pair[1] - pair[0];
        edge.dot(axis) >= edge.cross(axis).abs()
    })
}

impl Spline {
    /// Agreement between quadrature rules can miss a short return between
    /// samples. Check the control polygon independently before displaying it.
    pub(crate) fn check_span_length(&self, span: (usize, f64, f64), estimate: f64, reach: f64, splits: &mut usize) -> Option<f64> {
        let (j, lo, hi) = span;
        let points = self.control.get(j..=j + self.degree)?;
        if self.weights.is_empty() && forward_edges(points) {
            return Some(estimate);
        }

        // Extract just this span. Work near zero to preserve small differences.
        // The caller has already scaled all rational weights to at least 1.
        let origin = *points.first()?;
        let local = Spline {
            degree: self.degree,
            knots: self.knots.get(j..=j + 2 * self.degree + 1)?.to_vec(),
            control: points.iter().map(|p| *p - origin).collect(),
            weights: self.weights.get(j..=j + self.degree).unwrap_or_default().to_vec(),
            ..Spline::default()
        };
        let root = extract_span_bezier(&local, lo, hi, 1.0, 0, lo, hi)?;
        let chord = |p: &[Vec2]| Some(p.first()?.dist(*p.last()?));
        let tolerance = 1e-13 * chord(&root.ctrl)?;
        let mut pending = vec![root];
        let mut length = 0.0;
        while let Some(piece) = pending.pop() {
            if !piece.positive_w {
                return None;
            }
            // Chord and control polygon bound a positive-weight Bézier's
            // length. Even 129 such gaps cost less than 1e-10 of this span.
            let low = chord(&piece.ctrl)?;
            let high: f64 = piece.ctrl.windows(2).map(|p| p[0].dist(p[1])).sum();
            if !high.is_finite() {
                return None;
            }
            if high - low <= tolerance {
                length += f64::midpoint(low, high);
            } else if forward_edges(&piece.ctrl) {
                let value = if piece.u0 == lo && piece.u1 == hi { estimate } else { self.display_panel(piece.u0, piece.u1, reach, splits)? };
                if value < low - tolerance || value > high + tolerance {
                    return None;
                }
                length += value;
            } else {
                if !spend(splits, 1) {
                    return None;
                }
                let (left, right) = piece.split_mid();
                if !(piece.u0 < left.u1 && left.u1 < piece.u1) {
                    return None;
                }
                pending.extend([right, left]);
            }
        }
        Some(length)
    }
}

/// Reusable span-indexed NURBS spline prepared for bounded intersection queries inside snap/modify.
///
/// The `_in_box` queries take what they do, in subdivision nodes, from `work`: several queries can
/// share it. One that comes to its end leaves 0 there and returns the hits found so far.
#[derive(Clone)]
pub struct PreparedSpline {
    spline: Spline,
    spans: Vec<RatBezier>,
    lo: f64,
    hi: f64,
    scale: f64,
}

impl PreparedSpline {
    /// [`Spline::eval`] without checking the whole knot vector again for every point.
    pub fn eval(&self, t: f64) -> Vec2 {
        self.spline.eval_valid(t, self.lo, self.hi)
    }

    /// [`Spline::derivative`] without checking the whole knot vector again for every point.
    pub fn derivative(&self, t: f64) -> Vec2 {
        self.spline.derivative_unchecked(t)
    }

    /// Prepare `sp` by extracting exact rational Bézier bounds for every non-empty knot span.
    /// Returns `None` if the spline is invalid or contains non-finite geometry.
    pub fn new(sp: &Spline) -> Option<Self> {
        if !is_finite_spline(sp) {
            return None;
        }
        let (lo, hi) = sp.domain();
        let scale = spline_scale(sp);
        let mut spans = Vec::new();
        for (j, u0, u1) in sp.indexed_knot_spans() {
            if let Some(bez) = extract_span_bezier(sp, lo, hi, scale, j, u0, u1) {
                spans.push(bez);
            }
        }
        Some(Self { spline: sp.clone(), spans, lo, hi, scale })
    }

    /// Exact intersections between this prepared spline and `line` (optionally clipped to `clip`).
    pub fn intersect_line_in_box(&self, line: &Line, infinite: bool, clip: Option<Bounds2>, work: &mut usize) -> Vec<(f64, Vec2)> {
        if !line.a.is_finite() || !line.b.is_finite() {
            return Vec::new();
        }
        let len = line.len();
        if len <= 1e-15 {
            return Vec::new();
        }
        let dir = (line.b - line.a) / len;
        let pad = end_slack(len, line.a, self.scale) / len;
        self.intersect_line_impl(line.a, dir, clip, work, &|_t, pt| {
            if !infinite {
                let u = (pt - line.a).dot(dir) / len;
                if !(-pad..=1.0 + pad).contains(&u) {
                    return false;
                }
            }
            clip.is_none_or(|b| b.contains(pt))
        })
    }

    /// Exact intersections with an infinite line or half-infinite ray from `base` along `dir`.
    pub fn intersect_ray_line_in_box(&self, base: Vec2, dir: Vec2, infinite: bool, clip: Option<Bounds2>, work: &mut usize) -> Vec<(f64, Vec2)> {
        if !base.is_finite() || !dir.is_finite() {
            return Vec::new();
        }
        let dlen = dir.len();
        if dlen <= 1e-15 {
            return Vec::new();
        }
        let u = dir * (1.0 / dlen);
        let tol = end_slack(0.0, base, self.scale);
        self.intersect_line_impl(base, u, clip, work, &|_t, pt| {
            if !infinite && (pt - base).dot(u) < -tol {
                return false;
            }
            clip.is_none_or(|b| b.contains(pt))
        })
    }

    /// Exact intersections with a full `circle` (optionally clipped to `clip`).
    pub fn intersect_circle_in_box(&self, circle: &Circle, clip: Option<Bounds2>, work: &mut usize) -> Vec<(f64, Vec2)> {
        if !circle.center.is_finite() || !circle.radius.is_finite() || circle.radius <= 1e-15 {
            return Vec::new();
        }
        self.intersect_circle_impl(circle, clip, work, &|_t, pt| clip.is_none_or(|b| b.contains(pt)))
    }

    /// Exact intersections with a bounded circular `arc` (including endpoint tolerance).
    pub fn intersect_arc_in_box(&self, arc: &Arc, clip: Option<Bounds2>, work: &mut usize) -> Vec<(f64, Vec2)> {
        if !arc.center.is_finite() || !arc.radius.is_finite() || arc.radius <= 1e-15 {
            return Vec::new();
        }
        let tol = end_slack(arc.radius, arc.center, self.scale);
        let p_start = arc.start_point();
        let p_end = arc.end_point();
        self.intersect_circle_impl(&Circle::new(arc.center, arc.radius), clip, work, &|_t, pt| {
            let on_arc = arc.contains_angle(arc.center.angle_to(pt)) || pt.near(p_start, tol) || pt.near(p_end, tol);
            on_arc && clip.is_none_or(|b| b.contains(pt))
        })
    }

    /// Exact intersections with a line or arc [`Segment`].
    pub fn intersect_segment_in_box(&self, seg: &Segment, clip: Option<Bounds2>, work: &mut usize) -> Vec<(f64, Vec2)> {
        match seg {
            Segment::Line(l) => self.intersect_line_in_box(l, false, clip, work),
            Segment::Arc { arc, .. } => self.intersect_arc_in_box(arc, clip, work),
        }
    }

    /// Exact intersections `(t_self, t_other, point)` between two prepared splines (optionally clipped to `clip`).
    pub fn intersect_spline_in_box(&self, other: &Self, clip: Option<Bounds2>, work: &mut usize) -> Vec<(f64, f64, Vec2)> {
        let scale = self.scale.max(other.scale);
        let tol = (scale * 1e-8).max(1e-12);
        let overlap_tol = (scale * 1e-7).max(1e-11);

        let in_clip = |s: &RatBezier| clip.is_none_or(|b| !s.positive_w || s.bb.expand(tol).intersects(&b));
        let a_active: Vec<RatBezier> = self.spans.iter().filter(|s| in_clip(s)).cloned().collect();
        let mut b_active: Vec<RatBezier> = other.spans.iter().filter(|s| in_clip(s)).cloned().collect();
        if a_active.is_empty() || b_active.is_empty() {
            return Vec::new();
        }

        b_active.sort_by(|x, y| x.bb.min.x.total_cmp(&y.bb.min.x));
        let mut b_prefix_max_x = Vec::with_capacity(b_active.len());
        let mut cur_max = f64::NEG_INFINITY;
        for b in &b_active {
            cur_max = cur_max.max(b.bb.max.x);
            b_prefix_max_x.push(cur_max);
        }

        const MAX_INITIAL_PAIR_OPS: usize = MAX_SUBDIV_NODES * 2;
        let mut stack: Vec<(RatBezier, RatBezier, usize)> = Vec::new();
        let mut pair_ops = 0usize;
        let mut tests = 0usize;
        'init_pairs: for sa in &a_active {
            let max_x = sa.bb.max.x + tol;
            let min_x = sa.bb.min.x - tol;
            let hi_idx = b_active.partition_point(|sb| sb.bb.min.x <= max_x);
            for pos in (0..hi_idx).rev() {
                if b_prefix_max_x.get(pos).is_some_and(|&mx| mx < min_x) {
                    break;
                }
                if stack.len() >= MAX_SUBDIV_NODES || pair_ops >= MAX_INITIAL_PAIR_OPS || tests >= MAX_PAIR_TESTS {
                    break 'init_pairs;
                }
                tests += 1;
                let Some(sb) = b_active.get(pos) else { continue };
                if sa.bb.expand(tol).intersects(&sb.bb) {
                    pair_ops += 1;
                    if !sub_spans_coincident(&self.spline, (self.lo, self.hi), sa, &other.spline, (other.lo, other.hi), sb, overlap_tol) {
                        stack.push((sa.clone(), sb.clone(), 0));
                    }
                }
            }
        }

        let mut hits: Vec<(f64, f64, Vec2)> = Vec::new();
        let mut popped = 0usize;

        while let Some((ba, bb_s, depth)) = stack.pop() {
            popped += 1;
            if !spend(work, 1) || popped > MAX_SUBDIV_NODES || hits.len() >= MAX_INTERSECTIONS {
                break;
            }
            if sub_spans_coincident(&self.spline, (self.lo, self.hi), &ba, &other.spline, (other.lo, other.hi), &bb_s, overlap_tol) {
                continue;
            }
            let d1 = ba.bb.min.dist(ba.bb.max);
            let d2 = bb_s.bb.min.dist(bb_s.bb.max);
            let flat_tol = tol * 100.0;
            let is_flat = bezier_flatness(&ba) <= flat_tol && bezier_flatness(&bb_s) <= flat_tol;
            if depth >= 14 || (d1.max(d2) <= scale * 0.01 && is_flat) {
                if !spend(work, if is_flat { LEAF_WORK } else { 4 * LEAF_WORK }) {
                    break;
                }
                let mut try_leaf = |u_lo: f64, u_hi: f64, v_lo: f64, v_hi: f64| {
                    if hits.len() >= MAX_INTERSECTIONS {
                        return;
                    }
                    if let Some(hit) = solve_spline_pair_leaf(&self.spline, &other.spline, (u_lo, u_hi), (v_lo, v_hi), scale, tol)
                        && clip.is_none_or(|b| b.contains(hit.2))
                    {
                        // One touch can be found from either side of it: the curves run the same way
                        // at both, and stay together in between.
                        let along = |u: f64, v: f64| {
                            let (a, b) = (self.derivative(u), other.derivative(v));
                            a.cross(b).abs() <= 1e-2 * a.len() * b.len()
                        };
                        let one_touch = |h: &(f64, f64, Vec2)| {
                            let (du, dv) = (hit.0 - h.0, hit.1 - h.1);
                            du.abs() <= 1e-3 * (self.hi - self.lo)
                                && dv.abs() <= 1e-3 * (other.hi - other.lo)
                                && along(h.0, h.1)
                                && along(hit.0, hit.1)
                                && [0.2, 0.45, 0.7].iter().all(|k| self.eval(h.0 + du * k).dist(other.eval(h.1 + dv * k)) <= tol)
                        };
                        let duplicate = hits.iter().any(|h| h.2.dist(hit.2) <= tol * 10.0 || one_touch(h));
                        if !duplicate && !hit_lies_on_overlap(&self.spline, &other.spline, hit.0, hit.1, scale, overlap_tol) {
                            hits.push(hit);
                        }
                    }
                };
                if is_flat {
                    try_leaf(ba.u0, ba.u1, bb_s.u0, bb_s.u1);
                } else {
                    let um = 0.5 * (ba.u0 + ba.u1);
                    let vm = 0.5 * (bb_s.u0 + bb_s.u1);
                    for &(ua, ub) in &[(ba.u0, um), (um, ba.u1)] {
                        for &(va, vb) in &[(bb_s.u0, vm), (vm, bb_s.u1)] {
                            try_leaf(ua, ub, va, vb);
                        }
                    }
                }
                continue;
            }
            if d1 >= d2 {
                let (la, ra) = ba.split_mid();
                for child in [ra, la] {
                    if in_clip(&child) && child.bb.expand(tol).intersects(&bb_s.bb) && stack.len() < MAX_SUBDIV_NODES {
                        stack.push((child, bb_s.clone(), depth + 1));
                    }
                }
            } else {
                let (lb, rb) = bb_s.split_mid();
                for child in [rb, lb] {
                    if in_clip(&child) && ba.bb.expand(tol).intersects(&child.bb) && stack.len() < MAX_SUBDIV_NODES {
                        stack.push((ba.clone(), child, depth + 1));
                    }
                }
            }
        }

        hits.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        hits
    }

    fn intersect_line_impl(
        &self,
        base: Vec2,
        dir_u: Vec2,
        clip: Option<Bounds2>,
        work: &mut usize,
        accept: &impl Fn(f64, Vec2) -> bool,
    ) -> Vec<(f64, Vec2)> {
        let st = ScalarTol::new(self.scale);
        let f = |t: f64| (self.spline.eval_valid(t, self.lo, self.hi) - base).cross(dir_u);
        let df = |t: f64| self.spline.derivative_unchecked(t).cross(dir_u);

        let mut stack: Vec<(RatBezier, usize)> = Vec::new();
        for s in self.spans.iter().rev() {
            if clip.is_some_and(|b| s.positive_w && !s.bb.expand(st.tol).intersects(&b)) {
                continue;
            }
            // Left out before the search counts its nodes: a long run of spans to one side of the
            // line would use them all up.
            let side = |p: &Vec2| (*p - base).cross(dir_u);
            if s.positive_w && (s.ctrl.iter().all(|p| side(p) > st.tol) || s.ctrl.iter().all(|p| side(p) < -st.tol)) {
                continue;
            }
            stack.push((s.clone(), 0));
        }

        let mut hits: Vec<(f64, Vec2)> = Vec::new();
        let mut nodes = 0usize;

        while let Some((bez, depth)) = stack.pop() {
            nodes += 1;
            if !spend(work, 1) || nodes > MAX_SUBDIV_NODES * 2 || hits.len() >= MAX_INTERSECTIONS {
                break;
            }
            if bez.positive_w {
                let mut d_min = f64::INFINITY;
                let mut d_max = f64::NEG_INFINITY;
                let mut d_abs_max = 0.0_f64;
                let mut sign_changes = 0usize;
                let mut prev_sign = 0i8;
                for &pt in &bez.ctrl {
                    let d = (pt - base).cross(dir_u);
                    d_min = d_min.min(d);
                    d_max = d_max.max(d);
                    d_abs_max = d_abs_max.max(d.abs());
                    let sgn = if d > st.root {
                        1
                    } else if d < -st.root {
                        -1
                    } else {
                        0
                    };
                    if sgn != 0 {
                        if prev_sign != 0 && sgn != prev_sign {
                            sign_changes += 1;
                        }
                        prev_sign = sgn;
                    }
                }
                let span_chord = bez.ctrl.first().zip(bez.ctrl.last()).map_or(0.0, |(a, b)| a.dist(*b));
                if d_min > st.tol || d_max < -st.tol || (sign_changes == 0 && span_chord >= self.scale * 2e-3 && d_abs_max <= st.overlap) {
                    continue;
                }
                let diag = bez.bb.min.dist(bez.bb.max);
                let may_have_multiple_or_tangency = sign_changes >= 2 || (sign_changes == 0 && d_min <= st.tol && d_max >= -st.tol);
                if depth < 14 && (sign_changes >= 2 || (may_have_multiple_or_tangency && diag > st.tol * 4.0)) {
                    let (l, r) = bez.split_mid();
                    stack.push((r, depth + 1));
                    stack.push((l, depth + 1));
                    continue;
                }
            } else if depth < 8 {
                let (l, r) = bez.split_mid();
                stack.push((r, depth + 1));
                stack.push((l, depth + 1));
                continue;
            }

            if depth <= 6
                && bez.bb.min.dist(bez.bb.max) >= self.scale * 2e-3
                && interval_is_scalar_coincident(bez.u0, bez.u1, st.overlap, self.spline.degree, &f)
            {
                continue;
            }
            if !spend(work, LEAF_WORK) {
                break;
            }
            self.collect_scalar_roots((bez.u0, bez.u1), st, &f, &df, accept, &mut hits);
        }

        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        hits
    }

    fn intersect_circle_impl(
        &self,
        circle: &Circle,
        clip: Option<Bounds2>,
        work: &mut usize,
        accept: &impl Fn(f64, Vec2) -> bool,
    ) -> Vec<(f64, Vec2)> {
        let st = ScalarTol::new(self.scale.max(circle.radius));
        let r = circle.radius;
        let r2 = r * r;
        let f = |t: f64| ((self.spline.eval_valid(t, self.lo, self.hi) - circle.center).len2() - r2) / (2.0 * r);
        let df = |t: f64| (self.spline.eval_valid(t, self.lo, self.hi) - circle.center).dot(self.spline.derivative_unchecked(t)) / r;

        let mut stack: Vec<(RatBezier, usize)> = Vec::new();
        for s in self.spans.iter().rev() {
            if clip.is_some_and(|b| s.positive_w && !s.bb.expand(st.tol).intersects(&b)) {
                continue;
            }
            if s.positive_w && !box_may_cross_circle(&s.bb, circle.center, r, st.tol) {
                continue;
            }
            if interval_is_scalar_coincident(s.u0, s.u1, st.overlap, 2 * self.spline.degree, &f) {
                continue;
            }
            stack.push((s.clone(), 0));
        }

        let mut hits: Vec<(f64, Vec2)> = Vec::new();
        let mut nodes = 0usize;

        while let Some((bez, depth)) = stack.pop() {
            nodes += 1;
            if !spend(work, 1) || nodes > MAX_SUBDIV_NODES * 2 || hits.len() >= MAX_INTERSECTIONS {
                break;
            }
            if bez.positive_w && !box_may_cross_circle(&bez.bb, circle.center, r, st.tol) {
                continue;
            }
            let diag = bez.bb.min.dist(bez.bb.max);
            if diag >= st.scale * 2e-3 && interval_is_scalar_coincident(bez.u0, bez.u1, st.overlap, 2 * self.spline.degree, &f) {
                continue;
            }
            if depth < 10 && diag > st.scale * 0.05 {
                let (l, r_child) = bez.split_mid();
                stack.push((r_child, depth + 1));
                stack.push((l, depth + 1));
                continue;
            }
            if !spend(work, LEAF_WORK) {
                break;
            }
            self.collect_scalar_roots((bez.u0, bez.u1), st, &f, &df, accept, &mut hits);
        }

        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        hits
    }
    fn collect_scalar_roots(
        &self,
        rng: (f64, f64),
        st: ScalarTol,
        f: &impl Fn(f64) -> f64,
        df: &impl Fn(f64) -> f64,
        accept: &impl Fn(f64, Vec2) -> bool,
        hits: &mut Vec<(f64, Vec2)>,
    ) {
        const N: usize = 8;
        let (a, b) = rng;
        if b <= a || !a.is_finite() || !b.is_finite() {
            return;
        }
        let ts: [f64; N + 1] = std::array::from_fn(|i| a + (b - a) * (f64::from(u32::try_from(i).unwrap_or(0)) / N as f64));
        let fs: [f64; N + 1] = ts.map(f);

        for i in 0..N {
            let (t0, t1) = (ts[i], ts[i + 1]);
            let (f0, f1) = (fs[i], fs[i + 1]);
            if !f0.is_finite() || !f1.is_finite() {
                continue;
            }
            if f0.abs() <= st.root {
                self.push_unique_scalar_hit(t0, &st, accept, hits);
            } else if (f1.abs() <= st.root || f0 * f1 < 0.0)
                && let Some(r) = newton_bisect((t0, f0), (t1, f1), (st.root, st.accept), f, df)
            {
                self.push_unique_scalar_hit(r, &st, accept, hits);
            }
        }

        for i in 1..N {
            let (fa, fm, fb) = (fs[i - 1], fs[i], fs[i + 1]);
            let same_sign = (fa > 0.0 && fm > 0.0 && fb > 0.0) || (fa < 0.0 && fm < 0.0 && fb < 0.0);
            if same_sign && fm.abs() <= 0.1 * st.scale && fm.abs() <= fa.abs() && fm.abs() <= fb.abs() {
                let (tmin, _) = golden_min_scalar(ts[i - 1], ts[i + 1], &|t| f(t).abs(), 48);
                if f(tmin).abs() <= st.tan {
                    self.push_unique_scalar_hit(tmin, &st, accept, hits);
                }
            }
        }
    }

    fn push_unique_scalar_hit(&self, t: f64, st: &ScalarTol, accept: &impl Fn(f64, Vec2) -> bool, hits: &mut Vec<(f64, Vec2)>) {
        if hits.len() >= MAX_INTERSECTIONS {
            return;
        }
        let pt = self.spline.eval_valid(t, self.lo, self.hi);
        if !pt.is_finite() || !accept(t, pt) {
            return;
        }
        // The same point again is the same hit, also at the two ends of a closed curve, unless the
        // curve leaves the point in between: it crosses itself there, and each visit is a hit.
        let span = self.hi - self.lo;
        let at_seam = |a: f64, b: f64| a.min(b) - self.lo <= 1e-9 * span && self.hi - a.max(b) <= 1e-9 * span;
        let stays =
            |a: f64, b: f64| [0.25, 0.5, 0.75].iter().all(|k| self.spline.eval_valid(a + (b - a) * k, self.lo, self.hi).dist(pt) <= st.tol * 20.0);
        let dup = hits.iter().any(|&(ht, hp)| hp.dist(pt) <= st.tol * 10.0 && (at_seam(ht, t) || stays(ht, t)));
        if !dup {
            hits.push((t, pt));
        }
    }
}

fn box_may_cross_circle(bb: &Bounds2, center: Vec2, r: f64, tol: f64) -> bool {
    let min_d2 = bounds_dist2(bb, center);
    if min_d2 > (r + tol) * (r + tol) {
        return false;
    }
    let dx = (center.x - bb.min.x).abs().max((center.x - bb.max.x).abs());
    let dy = (center.y - bb.min.y).abs().max((center.y - bb.max.y).abs());
    let max_d = dx.hypot(dy);
    max_d + tol >= r
}

fn bounds_dist2(bb: &Bounds2, p: Vec2) -> f64 {
    if bb.is_empty() {
        return f64::INFINITY;
    }
    let dx = if p.x < bb.min.x {
        bb.min.x - p.x
    } else if p.x > bb.max.x {
        p.x - bb.max.x
    } else {
        0.0
    };
    let dy = if p.y < bb.min.y {
        bb.min.y - p.y
    } else if p.y > bb.max.y {
        p.y - bb.max.y
    } else {
        0.0
    };
    dx * dx + dy * dy
}

/// Whether `f`, zero in at most `zeros` places of one span unless it is zero all along it, is zero all
/// along `a..b`: it is at more places than that.
fn interval_is_scalar_coincident(a: f64, b: f64, overlap_tol: f64, zeros: usize, f: &impl Fn(f64) -> f64) -> bool {
    let n = u32::try_from(zeros.max(4) + 1).unwrap_or(u32::MAX);
    (0..n).all(|i| {
        let v = f(a + (b - a) * ((f64::from(i) + 0.5) / f64::from(n)));
        v.is_finite() && v.abs() <= overlap_tol
    })
}

fn bezier_flatness(b: &RatBezier) -> f64 {
    if !b.positive_w || b.ctrl.len() < 2 {
        return f64::INFINITY;
    }
    if b.ctrl.len() == 2 {
        return 0.0;
    }
    let (Some(&a), Some(&c)) = (b.ctrl.first(), b.ctrl.last()) else {
        return f64::INFINITY;
    };
    let ab = c - a;
    let len = ab.len();
    let mut max_d = 0.0_f64;
    for p in b.ctrl.iter().skip(1).take(b.ctrl.len().saturating_sub(2)) {
        let d = if len > 1e-18 { (*p - a).cross(ab).abs() / len } else { p.dist(a) };
        max_d = max_d.max(d);
    }
    max_d
}

#[derive(Clone, Copy)]
struct ScalarTol {
    scale: f64,
    tol: f64,
    root: f64,
    accept: f64,
    tan: f64,
    overlap: f64,
}

impl ScalarTol {
    fn new(scale: f64) -> Self {
        Self {
            scale,
            tol: (scale * 1e-8).max(1e-12),
            root: (scale * 1e-13).max(1e-15),
            accept: (scale * 1e-8).max(1e-12),
            tan: (scale * 1e-8).max(1e-12),
            overlap: (scale * 1e-7).max(1e-11),
        }
    }
}

fn closest_on_interval(sp: &Spline, dom: (f64, f64), rng: (f64, f64), q: Vec2) -> (f64, Vec2, f64) {
    let (tmin, d2) = golden_min_scalar(rng.0, rng.1, &|u| (sp.eval_valid(u, dom.0, dom.1) - q).len2(), 54);
    let pt = sp.eval_valid(tmin, dom.0, dom.1);
    (tmin, pt, d2)
}

fn sub_spans_coincident(s1: &Spline, dom1: (f64, f64), b1: &RatBezier, s2: &Spline, dom2: (f64, f64), b2: &RatBezier, overlap_tol: f64) -> bool {
    let min_span = b1.bb.min.dist(b1.bb.max).min(b2.bb.min.dist(b2.bb.max));
    if min_span < overlap_tol * 200.0 {
        return false;
    }
    let tol2 = overlap_tol * overlap_tol;
    let mut all_close = true;
    let mut prev_pt: Option<Vec2> = None;
    let mut span_len = 0.0_f64;
    for k in [0.1, 0.5, 0.9] {
        let u = b1.u0 + (b1.u1 - b1.u0) * k;
        let p = s1.eval_valid(u, dom1.0, dom1.1);
        if let Some(prev) = prev_pt {
            span_len += prev.dist(p);
        }
        prev_pt = Some(p);
        let (v, _q, d2) = closest_on_interval(s2, dom2, (b2.u0, b2.u1), p);
        if !d2.is_finite() || d2 > tol2 {
            all_close = false;
            break;
        }
        let d1 = s1.derivative_unchecked(u);
        let d2v = s2.derivative_unchecked(v);
        let n1 = d1.len();
        let n2 = d2v.len();
        if n1 > 1e-18 && n2 > 1e-18 && d1.cross(d2v).abs() > 1e-3 * n1 * n2 {
            all_close = false;
            break;
        }
    }
    all_close && span_len > overlap_tol * 200.0
}

fn hit_lies_on_overlap(s1: &Spline, s2: &Spline, u: f64, v: f64, scale: f64, overlap_tol: f64) -> bool {
    let (lo1, hi1) = s1.domain();
    let d1 = s1.derivative_unchecked(u);
    let d2 = s2.derivative_unchecked(v);
    let (n1, n2) = (d1.len(), d2.len());
    if n1 > 1e-18 && n2 > 1e-18 && d1.cross(d2).abs() > 1e-3 * n1 * n2 {
        return false;
    }
    let step_world = (scale * 5e-3).max(overlap_tol * 400.0);
    let du = if n1 > 1e-18 { (step_world / n1).clamp(1e-9 * (hi1 - lo1), 0.1 * (hi1 - lo1)) } else { 0.02 * (hi1 - lo1) };
    let origin = s1.eval_valid(u, lo1, hi1);
    let side_overlaps = |dir: f64| -> bool {
        let end_u = (u + dir * du).clamp(lo1, hi1);
        let span_du = end_u - u;
        if span_du.abs() <= 1e-12 * (hi1 - lo1) {
            return false;
        }
        let end_pt = s1.eval_valid(end_u, lo1, hi1);
        if end_pt.dist(origin) <= overlap_tol * 200.0 {
            return false;
        }
        [0.25, 0.5, 0.75, 1.0].iter().all(|&k| {
            let uk = u + span_du * k;
            let pk = s1.eval_valid(uk, lo1, hi1);
            s2.closest_param(pk).is_some_and(|(vk, qk)| {
                if qk.dist(pk) > overlap_tol {
                    return false;
                }
                let t1 = s1.derivative_unchecked(uk);
                let t2 = s2.derivative_unchecked(vk);
                let (m1, m2) = (t1.len(), t2.len());
                m1 <= 1e-18 || m2 <= 1e-18 || t1.cross(t2).abs() <= 5e-3 * m1 * m2
            })
        })
    };
    side_overlaps(1.0) || side_overlaps(-1.0)
}

fn second_derivative(sp: &Spline, t: f64, lo: f64, hi: f64) -> Vec2 {
    let h = ((hi - lo) * 1e-6).max(1e-15);
    let ta = (t - h).max(lo);
    let tb = (t + h).min(hi);
    let dt = tb - ta;
    if dt <= 0.0 {
        return Vec2::ZERO;
    }
    let d2 = (sp.derivative_unchecked(tb) - sp.derivative_unchecked(ta)) / dt;
    if d2.is_finite() { d2 } else { Vec2::ZERO }
}

fn golden_min_scalar(mut a: f64, mut b: f64, f: &impl Fn(f64) -> f64, iters: usize) -> (f64, f64) {
    const INV_PHI: f64 = 0.618_033_988_749_894_9;
    let mut c = b - INV_PHI * (b - a);
    let mut d = a + INV_PHI * (b - a);
    let mut fc = f(c);
    let mut fd = f(d);
    for _ in 0..iters {
        if fc < fd {
            b = d;
            d = c;
            fd = fc;
            c = b - INV_PHI * (b - a);
            fc = f(c);
        } else {
            a = c;
            c = d;
            fc = fd;
            d = a + INV_PHI * (b - a);
            fd = f(d);
        }
    }
    let m = 0.5 * (a + b);
    (m, f(m))
}

fn refine_closest_candidate(sp: &Spline, p: Vec2, dom: (f64, f64), scale: f64, bracket: (f64, f64), mut t: f64) -> (f64, Vec2, f64) {
    let (lo, hi) = dom;
    let (b_lo, b_hi) = bracket;
    let g_fn = |u: f64| {
        let pt = sp.eval_valid(u, lo, hi);
        let d1 = sp.derivative_unchecked(u);
        (pt - p).dot(d1)
    };
    let dg_fn = |u: f64| {
        let pt = sp.eval_valid(u, lo, hi);
        let d1 = sp.derivative_unchecked(u);
        let d2 = second_derivative(sp, u, lo, hi);
        d1.len2() + (pt - p).dot(d2)
    };
    let d1_ref = sp
        .derivative_unchecked(b_lo)
        .len()
        .max(sp.derivative_unchecked(b_hi).len())
        .max(sp.derivative_unchecked(t).len())
        .max(scale / (hi - lo).max(1e-30))
        .max(1e-30);
    let g_tol = 1e-13 * scale * d1_ref;
    let g_accept = 1e-6 * scale * d1_ref;
    let ga = g_fn(b_lo);
    let gb = g_fn(b_hi);
    if ga.is_finite()
        && gb.is_finite()
        && ga <= 0.0
        && gb >= 0.0
        && let Some(root_t) = newton_bisect((b_lo, ga), (b_hi, gb), (g_tol, g_accept), &g_fn, &dg_fn)
    {
        let pt = sp.eval_valid(root_t, lo, hi);
        return (root_t, pt, (pt - p).len2());
    }

    let mut best_pt = sp.eval_valid(t, lo, hi);
    let mut best_d2 = (best_pt - p).len2();
    let domain_tol = 1e-13 * (hi - lo);

    for _ in 0..24 {
        let d1 = sp.derivative_unchecked(t);
        let d2 = second_derivative(sp, t, lo, hi);
        let diff = best_pt - p;
        let g = diff.dot(d1);
        if g.abs() <= 1e-12 * scale * d1.len().max(1e-30) {
            break;
        }
        let dg = d1.len2() + diff.dot(d2);
        if dg <= 0.0 {
            break;
        }
        let raw_step = -g / dg;
        let mut alpha = 1.0;
        let mut improved = false;
        for _ in 0..5 {
            let cand_t = (t + raw_step * alpha).clamp(b_lo, b_hi);
            let cand_pt = sp.eval_valid(cand_t, lo, hi);
            let cand_d2 = (cand_pt - p).len2();
            if cand_d2 < best_d2 {
                let delta = (cand_t - t).abs();
                t = cand_t;
                best_pt = cand_pt;
                best_d2 = cand_d2;
                improved = true;
                if delta <= domain_tol {
                    return (t, best_pt, best_d2);
                }
                break;
            }
            alpha *= 0.5;
        }
        if !improved {
            break;
        }
    }

    let (gt, gd2) = golden_min_scalar(b_lo, b_hi, &|u| (sp.eval_valid(u, lo, hi) - p).len2(), 36);
    if gd2 < best_d2 {
        let gpt = sp.eval_valid(gt, lo, hi);
        return (gt, gpt, gd2);
    }
    (t, best_pt, best_d2)
}

/// A lower bound for the distance from `p` to a span of positive weights: the span lies in the box
/// of its control points, and no further from their chord than the farthest of them.
fn distance_bound(bez: &RatBezier, p: Vec2) -> f64 {
    let Some((first, last)) = bez.ctrl.first().zip(bez.ctrl.last()) else { return 0.0 };
    let chord = Line::new(*first, *last);
    let off = bez.ctrl.iter().map(|c| chord.dist(*c)).fold(0.0, f64::max);
    (chord.dist(p) - off).max(bounds_dist2(&bez.bb, p).sqrt())
}

fn newton_bisect(end_a: (f64, f64), end_b: (f64, f64), tols: (f64, f64), f: &impl Fn(f64) -> f64, df: &impl Fn(f64) -> f64) -> Option<f64> {
    let (mut a, mut fa) = end_a;
    let (mut b, mut fb) = end_b;
    let (tol, accept_tol) = tols;
    if !fa.is_finite() || !fb.is_finite() {
        return None;
    }
    if fa.abs() <= tol {
        return Some(a);
    }
    if fb.abs() <= tol {
        return Some(b);
    }
    if fa * fb > 0.0 {
        return None;
    }
    if a > b {
        std::mem::swap(&mut a, &mut b);
        std::mem::swap(&mut fa, &mut fb);
    }
    let mut t = 0.5 * (a + b);
    for _ in 0..64 {
        let ft = f(t);
        if !ft.is_finite() {
            return None;
        }
        if ft.abs() <= tol {
            return Some(t);
        }
        if t == a || t == b {
            break;
        }
        if fa * ft <= 0.0 {
            b = t;
            fb = ft;
        } else {
            a = t;
            fa = ft;
        }
        let d = df(t);
        let next = if d.is_finite() && d != 0.0 { t - ft / d } else { 0.5 * (a + b) };
        t = if next > a && next < b { next } else { 0.5 * (a + b) };
    }
    let ft = f(t);
    let mut best = (ft.abs(), t);
    if fa.abs() < best.0 {
        best = (fa.abs(), a);
    }
    if fb.abs() < best.0 {
        best = (fb.abs(), b);
    }
    (best.0.is_finite() && best.0 <= accept_tol).then_some(best.1)
}

fn solve_spline_pair_leaf(s1: &Spline, s2: &Spline, u_rng: (f64, f64), v_rng: (f64, f64), scale: f64, tol: f64) -> Option<(f64, f64, Vec2)> {
    let ((lo1, hi1), (lo2, hi2)) = (s1.domain(), s2.domain());
    let ((u0, u1), (v0, v1)) = (u_rng, v_rng);
    let pad_u = 0.1 * (u1 - u0);
    let pad_v = 0.1 * (v1 - v0);
    let u_min = (u0 - pad_u).max(lo1);
    let u_max = (u1 + pad_u).min(hi1);
    let v_min = (v0 - pad_v).max(lo2);
    let v_max = (v1 + pad_v).min(hi2);

    let mut u = 0.5 * (u0 + u1);
    let mut v = 0.5 * (v0 + v1);
    let mut p1 = s1.eval_valid(u, lo1, hi1);
    let mut p2 = s2.eval_valid(v, lo2, hi2);
    let mut f = p1 - p2;
    let mut res2 = f.len2();
    let tight_tol = (scale * 1e-12).max(1e-14);

    for _ in 0..20 {
        if res2 <= tight_tol * tight_tol {
            return Some((u, v, p1.mid(p2)));
        }
        let d1 = s1.derivative_unchecked(u);
        let d2 = s2.derivative_unchecked(v);
        let det = d1.cross(d2);
        if det.abs() <= 1e-10 * d1.len() * d2.len() {
            break;
        }
        let du = d2.cross(f) / det;
        let dv = d1.cross(f) / det;
        if !(du.is_finite() && dv.is_finite()) {
            break;
        }
        let mut alpha = 1.0;
        let mut improved = false;
        for _ in 0..5 {
            let nu = (u + du * alpha).clamp(u_min, u_max);
            let nv = (v + dv * alpha).clamp(v_min, v_max);
            let np1 = s1.eval_valid(nu, lo1, hi1);
            let np2 = s2.eval_valid(nv, lo2, hi2);
            let nf = np1 - np2;
            let nres2 = nf.len2();
            if nres2 < res2 {
                u = nu;
                v = nv;
                p1 = np1;
                p2 = np2;
                f = nf;
                res2 = nres2;
                improved = true;
                break;
            }
            alpha *= 0.5;
        }
        if !improved {
            break;
        }
    }

    if res2 > tight_tol * tight_tol && res2 < (0.05 * scale) * (0.05 * scale) {
        for _ in 0..20 {
            let (nv, _) = golden_min_scalar(v_min, v_max, &|vv| (s2.eval_valid(vv, lo2, hi2) - p1).len2(), 32);
            v = nv;
            p2 = s2.eval_valid(v, lo2, hi2);
            let (nu, nr2) = golden_min_scalar(u_min, u_max, &|uu| (s1.eval_valid(uu, lo1, hi1) - p2).len2(), 32);
            u = nu;
            p1 = s1.eval_valid(u, lo1, hi1);
            res2 = nr2;
            if res2 <= tight_tol * tight_tol {
                break;
            }
        }
    }

    (res2 <= tol * tol).then(|| (u, v, p1.mid(p2)))
}

impl Spline {
    /// Exact `(parameter, point)` on the spline closest to `p` across the entire spline domain
    /// (convex-hull pruning + full span coverage + safeguarded Newton-Raphson + golden-section
    /// polish, then subdivision of the spans of positive weights that can still come nearer).
    /// Returns `None` if the spline or `p` is invalid.
    pub fn closest_param(&self, p: Vec2) -> Option<(f64, Vec2)> {
        if !is_finite_spline(self) || !p.is_finite() {
            return None;
        }
        let (lo, hi) = self.domain();
        let scale = spline_scale(self);
        let spans: Vec<(usize, f64, f64)> = self.indexed_knot_spans().collect();
        if spans.is_empty() {
            let pt = self.eval_valid(lo, lo, hi);
            return Some((lo, pt));
        }

        if self.degree == 1 && self.weights.is_empty() {
            let mut best: Option<(f64, Vec2, f64)> = None;
            for (j, a, b) in spans {
                let (Some(&p0), Some(&p1)) = (self.control.get(j), self.control.get(j + 1)) else {
                    continue;
                };
                let d = p1 - p0;
                let d2_seg = d.len2();
                let frac = if d2_seg > 0.0 { ((p - p0).dot(d) / d2_seg).clamp(0.0, 1.0) } else { 0.0 };
                let t = a + (b - a) * frac;
                let pt = p0 + d * frac;
                let dist2 = (pt - p).len2();
                if dist2.is_finite() && best.is_none_or(|(_, _, bd2)| dist2 < bd2) {
                    best = Some((t, pt, dist2));
                }
            }
            return best.map(|(t, pt, _)| (t, pt));
        }

        // Evaluate every span endpoint first so we have a safe upper bound across the full domain
        // before convex-hull pruning (no span is ever dropped past a count cap).
        let mut best: Option<(f64, Vec2, f64)> = None;
        for ep in spans.iter().map(|&(_, a, _)| a).chain(std::iter::once(hi)) {
            let pt = self.eval_valid(ep, lo, hi);
            let d2 = (pt - p).len2();
            if d2.is_finite() && best.is_none_or(|(_, _, bd2)| d2 < bd2) {
                best = Some((ep, pt, d2));
            }
        }
        let mut upper_d2 = best.map_or(f64::INFINITY, |(_, _, d2)| d2);

        let positive_global = self.weights.iter().all(|w| *w > 0.0);
        let p_deg = self.degree;
        let mut candidates: Vec<(f64, usize, f64, f64)> = spans
            .into_iter()
            .filter_map(|(j, a, b)| {
                let hull_d2 = if positive_global {
                    let slice = self.control.get(j..=j + p_deg).unwrap_or(&[]);
                    let hull = Bounds2::from_points(slice.iter().copied());
                    bounds_dist2(&hull, p)
                } else {
                    0.0
                };
                (hull_d2 <= upper_d2 * 1.0001 + 1e-18).then_some((hull_d2, j, a, b))
            })
            .collect();
        candidates.sort_by(|x, y| x.0.total_cmp(&y.0));

        // The distance along a span can dip as many times as its degree: enough samples to see each.
        let steps = (MAX_CLOSEST_SAMPLES / candidates.len().max(1)).clamp(4, (8 * p_deg).max(8));
        let steps_f = f64::from(u32::try_from(steps).unwrap_or(4));

        for &(hull_d2, _, a, b) in &candidates {
            if hull_d2 > upper_d2 * 1.0001 + 1e-18 {
                continue;
            }
            let mut ts = Vec::with_capacity(steps + 1);
            let mut ds = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let t = if i == steps { b } else { a + (b - a) * (f64::from(u32::try_from(i).unwrap_or(0)) / steps_f) };
                let pt = self.eval_valid(t, lo, hi);
                let d2 = (pt - p).len2();
                if d2 < upper_d2 {
                    upper_d2 = d2;
                }
                ts.push(t);
                ds.push(d2);
            }
            for i in 0..ts.len() {
                let (Some(&t), Some(&d)) = (ts.get(i), ds.get(i)) else { continue };
                let prev_d = i.checked_sub(1).and_then(|k| ds.get(k)).copied().unwrap_or(f64::INFINITY);
                let next_d = ds.get(i + 1).copied().unwrap_or(f64::INFINITY);
                if d <= prev_d && d <= next_d {
                    let b_lo = i.checked_sub(1).and_then(|k| ts.get(k)).copied().unwrap_or(a);
                    let b_hi = ts.get(i + 1).copied().unwrap_or(b);
                    let cand = refine_closest_candidate(self, p, (lo, hi), scale, (b_lo, b_hi), t);
                    if best.is_none_or(|(_, _, bd2)| cand.2 < bd2) {
                        best = Some(cand);
                        upper_d2 = cand.2.min(upper_d2);
                    }
                }
            }
        }
        // The samples can step over a dip: split every span that may still come nearer than the
        // point found, until none can.
        let tol = scale * 1e-9;
        let mut nodes = 0usize;
        'spans: for &(hull_d2, j, a, b) in &candidates {
            if best.is_some_and(|(_, _, d2)| hull_d2.sqrt() >= d2.sqrt() - tol) {
                continue;
            }
            let mut stack: Vec<RatBezier> = extract_span_bezier(self, lo, hi, scale, j, a, b).into_iter().collect();
            while let Some(bez) = stack.pop() {
                nodes += 1;
                if nodes > MAX_CLOSEST_NODES {
                    break 'spans;
                }
                let Some((_, _, d2)) = best else { break 'spans };
                let um = 0.5 * (bez.u0 + bez.u1);
                if !bez.positive_w || distance_bound(&bez, p) >= d2.sqrt() - tol || !(um > bez.u0 && um < bez.u1) {
                    continue;
                }
                let pt = self.eval_valid(um, lo, hi);
                let mid_d2 = (pt - p).len2();
                if mid_d2.sqrt() < d2.sqrt() - tol {
                    let polished = refine_closest_candidate(self, p, (lo, hi), scale, (bez.u0, bez.u1), um);
                    best = Some(if polished.2 < mid_d2 { polished } else { (um, pt, mid_d2) });
                }
                let (left, right) = bez.split_mid();
                stack.push(right);
                stack.push(left);
            }
        }
        best.map(|(t, pt, _)| (t, pt))
    }

    /// Point on the spline closest to `p`.
    pub fn closest(&self, p: Vec2) -> Option<Vec2> {
        self.closest_param(p).map(|(_, pt)| pt)
    }

    /// Exact intersections between the spline and `line` (finite segment unless `infinite` is true).
    pub fn intersect_line(&self, line: &Line, infinite: bool) -> Vec<(f64, Vec2)> {
        let Some(prep) = PreparedSpline::new(self) else {
            return Vec::new();
        };
        prep.intersect_line_in_box(line, infinite, None, &mut { usize::MAX })
    }

    /// Exact intersections between the spline and a ray/line specified by `base` and direction `dir`.
    pub fn intersect_ray_line(&self, base: Vec2, dir: Vec2, infinite: bool) -> Vec<(f64, Vec2)> {
        let Some(prep) = PreparedSpline::new(self) else {
            return Vec::new();
        };
        prep.intersect_ray_line_in_box(base, dir, infinite, None, &mut { usize::MAX })
    }

    /// Exact intersections between the spline and a full `circle`.
    pub fn intersect_circle(&self, circle: &Circle) -> Vec<(f64, Vec2)> {
        let Some(prep) = PreparedSpline::new(self) else {
            return Vec::new();
        };
        prep.intersect_circle_in_box(circle, None, &mut { usize::MAX })
    }

    /// Exact intersections between the spline and a circular `arc`.
    pub fn intersect_arc(&self, arc: &Arc) -> Vec<(f64, Vec2)> {
        let Some(prep) = PreparedSpline::new(self) else {
            return Vec::new();
        };
        prep.intersect_arc_in_box(arc, None, &mut { usize::MAX })
    }

    /// Exact intersections between the spline and a line/arc [`Segment`].
    pub fn intersect_segment(&self, seg: &Segment) -> Vec<(f64, Vec2)> {
        match seg {
            Segment::Line(l) => self.intersect_line(l, false),
            Segment::Arc { arc, .. } => self.intersect_arc(arc),
        }
    }

    /// Exact intersections `(t_self, t_other, point)` between two valid splines, capped at
    /// `MAX_INTERSECTIONS` distinct hits and `MAX_SUBDIV_NODES` subdivision nodes.
    pub fn intersect_spline(&self, other: &Spline) -> Vec<(f64, f64, Vec2)> {
        let (Some(a), Some(b)) = (PreparedSpline::new(self), PreparedSpline::new(other)) else {
            return Vec::new();
        };
        a.intersect_spline_in_box(&b, None, &mut { usize::MAX })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PI;

    fn sample_cubic() -> Spline {
        Spline::from_fit_points(&[Vec2::new(0.0, 0.0), Vec2::new(3.0, 4.0), Vec2::new(6.0, -2.0), Vec2::new(10.0, 1.0)])
    }

    #[test]
    fn boehm_bezier_extraction_matches_spline_eval_across_knots() {
        // Unclamped uniform cubic + closed periodic spline + rational conic.
        let unclamped = Spline {
            degree: 3,
            knots: vec![-3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0],
            control: vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 3.0), Vec2::new(3.0, -1.0), Vec2::new(5.0, 2.0)],
            weights: Vec::new(),
            fit: Vec::new(),
            closed: false,
            fit_opts: Default::default(),
        };
        let closed = Spline::from_fit_points_closed(&[Vec2::new(2.0, 0.0), Vec2::new(0.0, 2.0), Vec2::new(-2.0, 0.0), Vec2::new(0.0, -2.0)]);
        let conic = Spline::from_conic_arc(Vec2::ZERO, Vec2::X * 5.0, Vec2::Y * 5.0, 0.0, PI / 2.0).unwrap();

        for sp in [&unclamped, &closed, &conic] {
            let prep = PreparedSpline::new(sp).unwrap();
            for span in &prep.spans {
                assert!(span.positive_w);
                for &k in &[0.0, 0.25, 0.5, 0.75, 1.0] {
                    let u = span.u0 + (span.u1 - span.u0) * k;
                    let ev = sp.eval(u);
                    // De Casteljau evaluate `span.hom` at local parameter `k`.
                    let mut w = span.hom.clone();
                    for _ in 0..span.hom.len().saturating_sub(1) {
                        for i in 0..w.len() - 1 {
                            w[i] = Hom2::lerp(w[i], w[i + 1], k);
                        }
                        w.pop();
                    }
                    let bpt = w[0].project();
                    assert!(ev.near(bpt, 1e-11), "ev={ev:?} vs bpt={bpt:?}");
                    assert!(span.bb.expand(1e-12).contains(ev), "bb={:?} must enclose {ev:?}", span.bb);
                }
            }
        }
    }

    #[test]
    fn closest_param_is_orthogonal_on_cubic_conic_closed_and_far_coords() {
        let sp = sample_cubic();
        let target = Vec2::new(4.2, 2.8);
        let (t, pt) = sp.closest_param(target).unwrap();
        let d1 = sp.derivative(t);
        let orth = (pt - target).dot(d1).abs() / (pt.dist(target) * d1.len());
        assert!(orth < 1e-11, "not orthogonal: {orth}");

        let quarter = Spline::from_conic_arc(Vec2::ZERO, Vec2::X * 5.0, Vec2::Y * 5.0, 0.0, PI / 2.0).unwrap();
        let q = Vec2::new(6.0, 6.0);
        let cp = quarter.closest(q).unwrap();
        assert!(cp.near(Vec2::new(5.0 / 2.0_f64.sqrt(), 5.0 / 2.0_f64.sqrt()), 1e-11), "{cp:?}");

        let off = Vec2::new(1_000_000.0, 2_000_000.0);
        let shifted = Spline { control: sp.control.iter().map(|c| *c + off).collect(), ..sp.clone() };
        let (ts, pts) = shifted.closest_param(target + off).unwrap();
        assert!((ts - t).abs() < 1e-9);
        assert!(pts.near(pt + off, 1e-9));

        let closed = Spline::from_fit_points_closed(&[Vec2::new(2.0, 0.0), Vec2::new(0.0, 2.0), Vec2::new(-2.0, 0.0), Vec2::new(0.0, -2.0)]);
        let cq = Vec2::new(0.0, 5.0);
        let (tc, c_top) = closed.closest_param(cq).unwrap();
        let cd = closed.derivative(tc);
        let c_orth = (c_top - cq).dot(cd).abs() / (c_top.dist(cq) * cd.len());
        assert!(c_orth < 1e-11, "closed spline not orthogonal: {c_orth}");
        assert!(c_top.dist(cq) <= Vec2::new(0.0, 2.0).dist(cq) + 1e-12, "{c_top:?}");
    }

    #[test]
    fn line_circle_and_arc_intersections_cover_crossings_and_tangency() {
        let sp = sample_cubic();
        let seg = Line::new(Vec2::new(-1.0, 1.0), Vec2::new(11.0, 1.0));
        let hits = sp.intersect_line(&seg, false);
        assert_eq!(hits.len(), 3, "{hits:?}");
        for &(t, pt) in &hits {
            assert!((pt.y - 1.0).abs() < 1e-11, "{pt:?}");
            assert!(sp.eval(t).near(pt, 1e-11));
        }

        let short = Line::new(Vec2::new(-1.0, 1.0), Vec2::new(1.0, 1.0));
        assert_eq!(sp.intersect_line(&short, false).len(), 1);
        assert_eq!(sp.intersect_line(&short, true).len(), 3);

        let arch = Spline::from_fit_points(&[Vec2::new(0.0, 0.0), Vec2::new(2.0, 2.0), Vec2::new(4.0, 0.0)]);
        let (lo, hi) = arch.domain();
        let apex = arch.eval(0.5 * (lo + hi));
        let tan_line = Line::new(Vec2::new(-1.0, apex.y), Vec2::new(5.0, apex.y));
        let thits = arch.intersect_line(&tan_line, false);
        assert_eq!(thits.len(), 1, "{thits:?}");
        assert!(thits[0].1.near(apex, 1e-8), "{thits:?}");

        let circ = Circle::new(Vec2::new(5.0, 1.0), 3.0);
        let chits = sp.intersect_circle(&circ);
        assert!(chits.len() >= 2, "{chits:?}");
        for &(t, pt) in &chits {
            assert!((pt.dist(circ.center) - circ.radius).abs() < 1e-10, "{pt:?}");
            assert!(sp.eval(t).near(pt, 1e-10));
        }
        let semi = Arc::new(circ.center, circ.radius, 0.0, PI);
        let ahits = sp.intersect_arc(&semi);
        assert!(ahits.len() < chits.len() && ahits.iter().all(|(_, pt)| pt.y >= 1.0 - 1e-9));
    }

    #[test]
    fn spline_spline_intersections_handle_cubics_rationals_tangents_and_invalid() {
        let s1 = sample_cubic();
        let s2 = Spline::from_fit_points(&[Vec2::new(0.0, 2.0), Vec2::new(4.0, -1.0), Vec2::new(8.0, 3.0), Vec2::new(10.0, -1.0)]);
        let hits = s1.intersect_spline(&s2);
        assert!(hits.len() >= 2, "expected multiple crossings, got {hits:?}");
        for &(u, v, pt) in &hits {
            assert!(s1.eval(u).near(pt, 1e-9) && s2.eval(v).near(pt, 1e-9), "{hits:?}");
        }

        let q = Spline::from_conic_arc(Vec2::ZERO, Vec2::X * 5.0, Vec2::Y * 5.0, 0.0, PI / 2.0).unwrap();
        let diag = Spline::from_control(vec![Vec2::ZERO, Vec2::new(2.0, 2.0), Vec2::new(4.0, 4.0), Vec2::new(6.0, 6.0)], 3);
        let qhits = q.intersect_spline(&diag);
        assert_eq!(qhits.len(), 1, "{qhits:?}");
        assert!(qhits[0].2.near(Vec2::new(5.0 / 2.0_f64.sqrt(), 5.0 / 2.0_f64.sqrt()), 1e-9));

        let far = Spline::from_fit_points(&[Vec2::new(100.0, 100.0), Vec2::new(110.0, 105.0), Vec2::new(120.0, 100.0)]);
        assert!(s1.intersect_spline(&far).is_empty());
        let bad = Spline::from_control(vec![Vec2::new(f64::NAN, 0.0), Vec2::X, Vec2::Y, Vec2::ZERO], 3);
        assert!(bad.closest(Vec2::ZERO).is_none());
        assert!(s1.intersect_spline(&bad).is_empty());
    }

    /// Two splines side by side that cross once: a box that leaves the crossing out saves the search
    /// for it, and work that several queries share ends them all.
    #[test]
    fn a_box_and_shared_work_bound_a_spline_intersection() {
        let wave = |gap: f64| {
            let control = [(0.0, gap), (30.0, 40.0 + gap), (60.0, -40.0 - gap), (100.0, -gap)];
            PreparedSpline::new(&Spline::from_control(control.map(|(x, y)| Vec2::new(x, y)).to_vec(), 3)).unwrap()
        };
        let (a, b) = (wave(0.0), wave(1e-3));
        let run = |clip: Option<Bounds2>, mut work: usize| {
            let before = work;
            let hits = a.intersect_spline_in_box(&b, clip, &mut work);
            (hits.len(), before - work, work)
        };
        let plenty = 1 << 30;
        let cross = a.eval(0.5);
        let around = |p: Vec2| Some(Bounds2::new(p, p).expand(1.0));
        let (found, near, _) = run(around(cross), plenty);
        let (none, aside, _) = run(around(a.eval(0.6)), plenty);
        let (_, whole, _) = run(None, plenty);
        assert!(found == 1 && none == 0 && aside < whole && near < whole, "{found} {none} {aside} {near} {whole}");
        assert_eq!(run(around(cross), near / 2).2, 0);
        assert_eq!(run(around(cross), 0).0, 0);
    }

    #[test]
    fn review_regression_cases_long_spans_overlap_seam_knots_and_high_degree() {
        // 1. Long spline (> 2048 spans): 3000-span degree-1 sawtooth; point in span 2700 is exact.
        let pts_3k: Vec<Vec2> = (0..=3000).map(|i| Vec2::new(i as f64, if i % 2 == 0 { 0.0 } else { 1.0 })).collect();
        let saw = Spline::from_control(pts_3k, 1);
        let q2700 = Vec2::new(2700.5, 0.5);
        let cp = saw.closest(q2700).unwrap();
        assert!(cp.near(q2700, 1e-9), "missed span 2700: {cp:?}");

        // Long spline-spline (> 192 spans): crossing in span 220 is found.
        let pts_250a: Vec<Vec2> = (0..=250).map(|i| Vec2::new(i as f64, 0.0)).collect();
        let mut pts_250b: Vec<Vec2> = (0..=250).map(|i| Vec2::new(i as f64, 1.0)).collect();
        pts_250b[221] = Vec2::new(221.0, -1.0);
        let sp_a = Spline::from_control(pts_250a, 1);
        let sp_b = Spline::from_control(pts_250b, 1);
        let lhits = sp_a.intersect_spline(&sp_b);
        assert_eq!(lhits.len(), 2, "{lhits:?}");
        assert!(lhits[0].2.near(Vec2::new(220.5, 0.0), 1e-9) && lhits[1].2.near(Vec2::new(221.5, 0.0), 1e-9));

        // 2. Coincident / overlapping curves must produce zero isolated hits.
        let conic = Spline::from_conic_arc(Vec2::ZERO, Vec2::X * 5.0, Vec2::Y * 5.0, 0.0, PI / 2.0).unwrap();
        assert!(conic.intersect_circle(&Circle::new(Vec2::ZERO, 5.0)).is_empty());
        assert!(conic.intersect_arc(&Arc::new(Vec2::ZERO, 5.0, 0.0, PI / 2.0)).is_empty());
        assert!(conic.intersect_spline(&conic).is_empty());
        let sc = sample_cubic();
        assert!(sc.intersect_spline(&sc).is_empty());
        let straight = Spline::from_control(vec![Vec2::ZERO, Vec2::new(8.0, 0.0)], 1);
        assert!(straight.intersect_line(&Line::new(Vec2::new(2.0, 0.0), Vec2::new(6.0, 0.0)), false).is_empty());

        // 3. Closed spline seam root reported once, not duplicated at lo and hi.
        let closed = Spline::from_fit_points_closed(&[Vec2::new(2.0, 0.0), Vec2::new(0.0, 2.0), Vec2::new(-2.0, 0.0), Vec2::new(0.0, -2.0)]);
        let seam_hits = closed.intersect_line(&Line::new(Vec2::new(-5.0, 0.0), Vec2::new(5.0, 0.0)), false);
        assert_eq!(seam_hits.len(), 2, "seam duplicated: {seam_hits:?}");

        // 4. Arc endpoint intersection preserved within rounding tolerance.
        let diag = Spline::from_control(vec![Vec2::ZERO, Vec2::new(5.0, 0.0)], 1);
        let arc_end = Arc::new(Vec2::ZERO, 5.0, 0.0, PI / 2.0);
        let ehits = diag.intersect_arc(&arc_end);
        assert_eq!(ehits.len(), 1, "{ehits:?}");
        assert!(ehits[0].1.near(Vec2::new(5.0, 0.0), 1e-9));

        // 5. Large knot scale [0,0,1e14,1e14] and large knot offset [1e12, 1e12+1/32].
        let scaled_k = Spline {
            degree: 1,
            knots: vec![0.0, 0.0, 1e14, 1e14],
            control: vec![Vec2::ZERO, Vec2::new(1.0, 0.0)],
            weights: Vec::new(),
            fit: Vec::new(),
            closed: false,
            fit_opts: Default::default(),
        };
        assert!(scaled_k.closest(Vec2::new(0.3, 0.0)).unwrap().near(Vec2::new(0.3, 0.0), 1e-11));

        let off_k = Spline {
            degree: 1,
            knots: vec![1e12, 1e12, 1e12 + 1.0 / 32.0, 1e12 + 1.0 / 32.0],
            control: vec![Vec2::ZERO, Vec2::new(1.0, 0.0)],
            weights: Vec::new(),
            fit: Vec::new(),
            closed: false,
            fit_opts: Default::default(),
        };
        let khits = off_k.intersect_line(&Line::new(Vec2::new(0.28125, -1.0), Vec2::new(0.28125, 1.0)), false);
        assert_eq!(khits.len(), 1, "{khits:?}");
        assert!(khits[0].1.near(Vec2::new(0.28125, 0.0), 1e-12), "{khits:?}");

        // 6. Double root inside one sample interval: (t, (t - 0.02)(t - 0.04)) in [0, 1].
        // Quadratic Bezier control points for y(t) = (t-0.02)(t-0.04): P0=(0, 0.0008), P1=(0.5, -0.0292), P2=(1, 0.9408).
        let dbl = Spline::from_control(vec![Vec2::new(0.0, 0.0008), Vec2::new(0.5, -0.0292), Vec2::new(1.0, 0.9408)], 2);
        let dhits = dbl.intersect_line(&Line::new(Vec2::new(-1.0, 0.0), Vec2::new(2.0, 0.0)), false);
        assert_eq!(dhits.len(), 2, "{dhits:?}");
        assert!(dhits[0].1.near(Vec2::new(0.02, 0.0), 1e-9) && dhits[1].1.near(Vec2::new(0.04, 0.0), 1e-9), "{dhits:?}");

        // 7. Finite extent filter before hit cap: 257-tooth zigzag cut by short segment at x=256.5.
        let zig_pts: Vec<Vec2> = (0..=257).map(|i| Vec2::new(i as f64, if i % 2 == 0 { 1.0 } else { -1.0 })).collect();
        let zig = Spline::from_control(zig_pts, 1);
        let zhits = zig.intersect_line(&Line::new(Vec2::new(256.25, 0.0), Vec2::new(256.75, 0.0)), false);
        assert_eq!(zhits.len(), 1, "{zhits:?}");
        assert!(zhits[0].1.near(Vec2::new(256.5, 0.0), 1e-9));

        // 8. Degree-13 oscillatory Bezier crossing y=0.5 (requires conservative convex-hull bounds).
        // Interpolate Bernstein coefficients of y(t) = ∏_{k=0..=12} (t - k/12) normalized so max ≈ 1 via degree 13 Chebyshev/oscillatory control points:
        let deg13 = Spline::from_control(
            (0..=13)
                .map(|i| {
                    let t = i as f64 / 13.0;
                    // Alternating high-amplitude Bernstein control points producing near-zero curve values until peak > 0.5.
                    let y = if i == 0 || i == 13 {
                        0.0
                    } else if i % 2 == 1 {
                        0.8
                    } else {
                        -0.8
                    };
                    Vec2::new(0.0, y + 0.05 * t)
                })
                .collect(),
            13,
        );
        let mid_y = deg13.eval(0.5 / 13.0).y;
        let horiz = Spline::from_control(vec![Vec2::new(-1.0, mid_y), Vec2::new(1.0, mid_y)], 1);
        assert!(!deg13.intersect_spline(&horiz).is_empty());

        // 9. Constant tail sharing (0,0) with earlier distinct crossing at (-1, 0).
        let mut t1_pts = vec![Vec2::new(-2.0, -1.0), Vec2::new(0.0, 1.0)];
        t1_pts.extend(std::iter::repeat_n(Vec2::ZERO, 30));
        let mut t2_pts = vec![Vec2::new(-2.0, 1.0), Vec2::new(0.0, -1.0)];
        t2_pts.extend(std::iter::repeat_n(Vec2::ZERO, 30));
        let t1 = Spline::from_control(t1_pts, 1);
        let t2 = Spline::from_control(t2_pts, 1);
        let thits = t1.intersect_spline(&t2);
        assert!(thits.iter().any(|(_, _, pt)| pt.near(Vec2::new(-1.0, 0.0), 1e-9)), "{thits:?}");

        // 10. Two crossings inside a small sub-0.05*scale box must both be returned, a touch there once.
        let flat_long = Spline::from_control(vec![Vec2::new(0.0, 0.0), Vec2::new(50.5, 0.0), Vec2::new(100.0, 0.0)], 2);
        let dip = |low: f64| Spline::from_control(vec![Vec2::new(0.0, 1.0), Vec2::new(50.5, low), Vec2::new(100.0, 1.0)], 2);
        let dip_long = dip(-1.0001);
        let double_box_hits = flat_long.intersect_spline(&dip_long);
        assert_eq!(double_box_hits.len(), 2, "missed double crossing inside small box: {double_box_hits:?}");
        let touch = flat_long.intersect_spline(&dip(-1.0));
        assert_eq!(touch.len(), 1, "one touch: {touch:?}");

        // 11. >40 local minima on degree-1 spline still finds the true global minimum (no truncate(32)).
        let mut zig50 = Vec::with_capacity(101);
        for i in 0..=100 {
            let y = if i % 2 == 0 { if i == 96 { 0.1 } else { 1.0 } } else { 2.0 };
            zig50.push(Vec2::new(i as f64, y));
        }
        let multi_min = Spline::from_control(zig50, 1);
        let cp50 = multi_min.closest(Vec2::new(96.0, 0.0)).unwrap();
        assert!(cp50.near(Vec2::new(96.0, 0.1), 1e-9), "missed 48th local min: {cp50:?}");
    }

    fn across(y: f64, x0: f64, x1: f64) -> Line {
        Line::new(Vec2::new(x0, y), Vec2::new(x1, y))
    }

    #[test]
    fn a_self_crossing_on_the_line_is_met_on_both_visits() {
        let bow = Spline::from_control(vec![Vec2::ZERO, Vec2::new(2.0, 2.0), Vec2::new(0.0, 2.0), Vec2::new(2.0, 0.0)], 1);
        let ts: Vec<f64> = bow.intersect_line(&across(1.0, -1.0, 3.0), false).into_iter().map(|(t, _)| t).collect();
        assert!(ts.len() == 2 && (ts[0] - 1.0 / 6.0).abs() < 1e-9 && (ts[1] - 5.0 / 6.0).abs() < 1e-9, "{ts:?}");
    }

    #[test]
    fn crossings_a_few_spans_apart_on_a_long_curve_are_all_kept() {
        let long = |y: &dyn Fn(u32) -> f64| Spline::from_control((0..=4_000).map(|i| Vec2::new(f64::from(i), y(i))).collect(), 1);
        let hits = long(&|i| if i == 0 || i == 2 { -1.0 } else { 1.0 }).intersect_spline(&long(&|_| 0.0));
        assert_eq!(hits.len(), 3, "{hits:?}");
    }

    #[test]
    fn spans_that_cannot_meet_the_line_do_not_use_up_the_search() {
        let mut control: Vec<Vec2> = (0..=17_000).map(|i| Vec2::new(f64::from(i), 1.0)).collect();
        control.push(Vec2::new(17_001.0, -1.0));
        let hits = Spline::from_control(control, 1).intersect_line(&across(0.0, -1.0, 17_002.0), false);
        assert!(hits.len() == 1 && hits[0].1.near(Vec2::new(17_000.5, 0.0), 1e-6), "{hits:?}");
    }

    #[test]
    fn the_end_of_an_edge_is_as_exact_beside_a_very_long_spline() {
        let long = Spline::from_control(vec![Vec2::new(0.0, -1e8), Vec2::new(0.0, 1e8)], 1);
        assert!(long.intersect_line(&across(0.0, 0.1, 0.6), false).is_empty(), "the line starts past the spline");
        assert_eq!(long.intersect_line(&across(0.0, 0.0, 0.6), false).len(), 1, "the line starts on it");
        assert!(long.intersect_ray_line(Vec2::new(0.1, 0.0), Vec2::X, false).is_empty(), "so does the ray");
        let arc = |end: f64| Arc::new(Vec2::new(-1.0, 0.0), 1.0, PI / 2.0, end);
        assert!(long.intersect_arc(&arc(1.95 * PI)).is_empty(), "the arc ends short of it");
    }

    #[test]
    fn a_curve_that_meets_a_circle_many_times_is_not_taken_for_a_part_of_it() {
        // x = 1 + 100(t-.05)(t-.25)(t-.5)(t-.75)(t-.95), y = 0: on the unit circle at five places.
        let x = [0.554_687_5, 3.082_812_5, -2.914_062_5, 4.914_062_5, -1.082_812_5, 1.445_312_5];
        let sp = Spline::from_control(x.map(|x| Vec2::new(x, 0.0)).to_vec(), 5);
        let hits = sp.intersect_circle(&Circle::new(Vec2::ZERO, 1.0));
        for t in [0.05, 0.25, 0.5, 0.75, 0.95] {
            assert!(hits.iter().any(|(u, _)| (u - t).abs() < 1e-6), "{t}: {hits:?}");
        }
    }

    /// Queries beside random splines, weighted and not, some of whose dips fall between the samples.
    #[test]
    fn the_closest_point_is_found_where_it_lies_between_two_samples() {
        let mut seed = 0x1234_5678_9abc_def1_u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            f64::from(u32::try_from(seed >> 32).unwrap()) / f64::from(u32::MAX)
        };
        for i in 0..300 {
            let (degree, n) = if i % 2 == 0 { (3, 6) } else { (2, 4) };
            let mut point = || Vec2::new(random() * 20.0 - 10.0, random() * 20.0 - 10.0);
            let mut sp = Spline::from_control((0..n).map(|_| point()).collect(), degree);
            sp.weights = (0..n).map(|_| 10f64.powf(random() * 4.0 - 2.0)).collect();
            let q = sp.eval(random()) + Vec2::new(random() - 0.5, random() - 0.5) * 0.02;
            let dense = (0..=4_000).map(|k| sp.eval(f64::from(k) / 4_000.0).dist(q)).fold(f64::INFINITY, f64::min);
            let found = sp.closest(q).unwrap().dist(q);
            assert!(found <= dense + 1e-6, "{i}: {found} away, though {dense} is there: {sp:?} {q:?}");
        }
    }

    #[test]
    fn the_closest_point_of_a_span_that_winds_a_lot_is_found() {
        let c = [(1.92, -5.13), (4.05, 5.51), (-7.14, 1.55), (4.62, 7.43), (-4.61, -9.67), (0.98, 1.88)];
        let sp = Spline::from_control(c.map(|(x, y)| Vec2::new(x, y)).to_vec(), 5);
        let dense = (0..=20_000).map(|i| sp.eval(f64::from(i) / 20_000.0).len()).fold(f64::INFINITY, f64::min);
        let found = sp.closest(Vec2::ZERO).unwrap().len();
        assert!(found <= dense + 1e-6, "{found} away, though {dense} is there");
    }
}
