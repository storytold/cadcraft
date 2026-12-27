//! Exact 2D planar booleans (`UNION`, `SUBTRACT`, `INTERSECT`) and exact point-in-loop queries
//! over closed line+arc loops (`Polyline` with bulges).

use std::collections::HashMap;

use crate::curve::circular_cap_area;
use crate::{Arc, Bounds2, Line, PI, PolyVertex, Polyline, Segment, TAU, Vec2, arc_to_bulge, bulge_to_arc, intersect_segments, norm_angle};

/// Upper bounds keeping planar arrangement construction predictable on hostile inputs.
pub const MAX_INPUT_SEGMENTS: usize = 20_000;
const MAX_PAIR_TESTS: usize = 10_000_000;
const MAX_CLASSIFY_STEPS: usize = 50_000_000;
const MAX_SUB_SEGMENTS: usize = 100_000;
const MAX_PENDING_SPLITS: usize = 200_000;
pub const MAX_OUTPUT_LOOPS: usize = 10_000;

/// Supported 2D region boolean operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoolOp {
    Union,
    Subtract,
    Intersect,
}

/// Errors returned by [`boolean_regions`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoolError {
    TooComplex,
    NonFinite,
}

fn all_finite(loops: &[Polyline]) -> bool {
    loops.iter().all(|l| l.vertices.iter().all(|v| v.p.is_finite() && v.bulge.is_finite()))
}

fn shift_loops(loops: &[Polyline], delta: Vec2) -> Vec<Polyline> {
    loops.iter().map(|l| Polyline { vertices: l.vertices.iter().map(|v| PolyVertex { p: v.p + delta, ..*v }).collect(), closed: l.closed }).collect()
}

fn split_arc_by_ts(arc: Arc, ccw: bool, ts_ccw: &[f64]) -> Vec<Segment> {
    let sweep = arc.sweep();
    let mut out = Vec::with_capacity(ts_ccw.len().saturating_sub(1));
    for w in ts_ccw.windows(2) {
        let (Some(&t0), Some(&t1)) = (w.first(), w.get(1)) else { continue };
        if t1 - t0 <= 1e-12 {
            continue;
        }
        let a0 = arc.start + sweep * t0;
        let a1 = arc.start + sweep * t1;
        out.push(Segment::Arc { arc: Arc::new(arc.center, arc.radius, a0, a1), ccw });
    }
    if !ccw {
        out.reverse();
    }
    out
}

#[derive(Clone, Copy)]
enum QuerySegKind {
    Line,
    Arc(Arc),
    ShallowArc { bulge: f64, ccw: bool },
}

fn eval_shallow_arc(p0: Vec2, p1: Vec2, bulge: f64, ccw: bool, su: f64) -> (Vec2, Vec2) {
    let chord = p1 - p0;
    let len = chord.len();
    if len <= 1e-18 {
        return (p0, Vec2::ZERO);
    }
    let w = 0.5 * len;
    let su = su.clamp(-w, w);
    let u_hat = chord / len;
    let n_hat = if ccw { -u_hat.perp() } else { u_hat.perp() };
    let b = bulge.abs();
    let b2 = b * b;
    let rad = (w * w * (1.0 + b2) * (1.0 + b2) - 4.0 * b2 * su * su).max(0.0).sqrt();
    let denom = rad + w * (1.0 - b2);
    let h = if denom > 0.0 { (w * w - su * su) * (2.0 * b) / denom } else { 0.0 };
    let dh = if rad > 1e-18 { -2.0 * b * su / rad } else { 0.0 };
    (p0.mid(p1) + u_hat * su + n_hat * h, u_hat + n_hat * dh)
}

fn dist_to_query_seg(s: &QuerySeg, p: Vec2) -> f64 {
    match s.kind {
        QuerySegKind::Line => {
            let d = s.p1 - s.p0;
            let l2 = d.len2();
            let t = if l2 > 0.0 { ((p - s.p0).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
            p.dist(s.p0 + d * t)
        }
        QuerySegKind::Arc(arc) => {
            if arc.contains_angle(arc.center.angle_to(p)) {
                (p.dist(arc.center) - arc.radius).abs()
            } else {
                p.dist(s.p0).min(p.dist(s.p1))
            }
        }
        QuerySegKind::ShallowArc { bulge, ccw } => {
            let chord = s.p1 - s.p0;
            let len = chord.len();
            if len <= 1e-18 {
                return p.dist(s.p0);
            }
            let w = 0.5 * len;
            let u_hat = chord / len;
            let mut su = (p - s.p0.mid(s.p1)).dot(u_hat).clamp(-w, w);
            for _ in 0..5 {
                let (pt, dt) = eval_shallow_arc(s.p0, s.p1, bulge, ccw, su);
                let dt2 = dt.len2();
                if dt2 <= 1e-30 {
                    break;
                }
                let step = (p - pt).dot(dt) / dt2;
                su = (su + step).clamp(-w, w);
                if step.abs() <= 1e-14 * w {
                    break;
                }
            }
            let (q, _) = eval_shallow_arc(s.p0, s.p1, bulge, ccw, su);
            p.dist(q).min(p.dist(s.p0)).min(p.dist(s.p1))
        }
    }
}

#[derive(Clone, Copy)]
struct QuerySeg {
    p0: Vec2,
    p1: Vec2,
    kind: QuerySegKind,
    min_y: f64,
    max_y: f64,
    max_x: f64,
}

impl QuerySeg {
    fn from_line(p0: Vec2, p1: Vec2, out_bb: &mut Bounds2) -> Option<Self> {
        if !(p0.is_finite() && p1.is_finite()) {
            return None;
        }
        *out_bb = out_bb.union(&Bounds2::new(p0, p1));
        Some(Self { p0, p1, kind: QuerySegKind::Line, min_y: p0.y.min(p1.y), max_y: p0.y.max(p1.y), max_x: p0.x.max(p1.x) })
    }

    fn from_arc_piece(p0: Vec2, p1: Vec2, arc: Arc, sweep: f64, ccw: bool, out_bb: &mut Bounds2) -> Option<Self> {
        if !(p0.is_finite() && p1.is_finite() && arc.center.is_finite() && arc.radius.is_finite()) {
            return None;
        }
        let mut bb = Bounds2::new(p0, p1);
        if sweep < 0.5 && sweep > 0.0 {
            let bulge = (0.25 * sweep).tan();
            let (mid_arc, _) = eval_shallow_arc(p0, p1, bulge, ccw, 0.0);
            if mid_arc.is_finite() {
                bb = bb.union(&Bounds2::new(mid_arc, mid_arc));
            }
            bb = bb.expand((0.5 * p0.dist(p1) * bulge * 1e-12).max(0.0));
            *out_bb = out_bb.union(&bb);
            return Some(Self {
                p0,
                p1,
                kind: QuerySegKind::ShallowArc { bulge, ccw },
                min_y: bb.min.y.min(p0.y).min(p1.y),
                max_y: bb.max.y.max(p0.y).max(p1.y),
                max_x: bb.max.x.max(p0.x).max(p1.x),
            });
        }
        bb = bb.union(&arc.bounds());
        *out_bb = out_bb.union(&bb);
        Some(Self {
            p0,
            p1,
            kind: QuerySegKind::Arc(arc),
            min_y: bb.min.y.min(p0.y).min(p1.y),
            max_y: bb.max.y.max(p0.y).max(p1.y),
            max_x: bb.max.x.max(p0.x).max(p1.x),
        })
    }
}

/// Pre-indexed closed line+arc loop for `O(log N)` exact point-in-loop queries with bit-exact
/// shared endpoints across adjacent segments and quadrant splits.
pub struct LoopQuery {
    bb: Bounds2,
    segs: Vec<QuerySeg>,
    prefix_max_y: Vec<f64>,
    raw_seg_count: usize,
    probe: Option<Vec2>,
    probes: Vec<Vec2>,
}

impl LoopQuery {
    /// Build a reusable spatial query structure from a closed polyline.
    pub fn new(poly: &Polyline) -> Self {
        let n = poly.vertices.len();
        let mut bb = Bounds2::EMPTY;
        let mut segs = Vec::with_capacity(n);
        let mut probe: Option<Vec2> = None;
        let mut raw_probes: Vec<Vec2> = Vec::new();

        for i in 0..n {
            let (Some(a), Some(b)) = (poly.vertices.get(i), poly.vertices.get((i + 1) % n)) else {
                continue;
            };
            if !(a.p.is_finite() && b.p.is_finite() && a.bulge.is_finite()) {
                continue;
            }
            if let Some((arc, ccw)) = bulge_to_arc(a.p, b.p, a.bulge) {
                if probe.is_none() && arc.len() > 1e-12 && arc.mid_point().is_finite() {
                    probe = Some(arc.mid_point());
                }
                let sweep = arc.sweep();
                let mut splits: Vec<(f64, Vec2)> = Vec::new();
                for k in 0..4u32 {
                    let ang = f64::from(k) * std::f64::consts::FRAC_PI_2;
                    let d = norm_angle(ang - arc.start);
                    if d > 1e-12 && d < sweep - 1e-12 {
                        let pt = match k {
                            0 => Vec2::new(arc.center.x + arc.radius, arc.center.y),
                            1 => Vec2::new(arc.center.x, arc.center.y + arc.radius),
                            2 => Vec2::new(arc.center.x - arc.radius, arc.center.y),
                            _ => Vec2::new(arc.center.x, arc.center.y - arc.radius),
                        };
                        splits.push((d / sweep, pt));
                    }
                }
                splits.sort_by(|x, y| x.0.total_cmp(&y.0));
                splits.dedup_by(|x, y| (x.0 - y.0).abs() <= 1e-12);

                let (ccw_start, ccw_end) = if ccw { (a.p, b.p) } else { (b.p, a.p) };
                let mut chain = Vec::with_capacity(splits.len() + 2);
                chain.push((0.0_f64, ccw_start));
                chain.extend(splits);
                chain.push((1.0_f64, ccw_end));

                for w in chain.windows(2) {
                    let (Some(&(t0, p0)), Some(&(t1, p1))) = (w.first(), w.get(1)) else { continue };
                    let piece_sweep = sweep * (t1 - t0);
                    let piece_arc = Arc::new(arc.center, arc.radius, arc.start + sweep * t0, arc.start + sweep * t1);
                    if let Some(qs) = QuerySeg::from_arc_piece(p0, p1, piece_arc, piece_sweep, true, &mut bb) {
                        segs.push(qs);
                    }
                    if raw_probes.len() < 32 && p0.dist(p1) > 1e-12 {
                        let m =
                            if piece_sweep < 0.5 { eval_shallow_arc(p0, p1, (0.25 * piece_sweep).tan(), true, 0.0).0 } else { piece_arc.mid_point() };
                        if m.is_finite() {
                            raw_probes.push(m);
                        }
                    }
                }
            } else {
                if a.p.dist(b.p) > 1e-12 {
                    let m = a.p.mid(b.p);
                    if m.is_finite() {
                        if probe.is_none() {
                            probe = Some(m);
                        }
                        if raw_probes.len() < 32 {
                            raw_probes.push(m);
                        }
                        if n <= 2 && raw_probes.len() < 32 {
                            raw_probes.push(a.p.lerp(b.p, 0.25));
                            raw_probes.push(a.p.lerp(b.p, 0.75));
                        }
                    }
                }
                if let Some(qs) = QuerySeg::from_line(a.p, b.p, &mut bb) {
                    segs.push(qs);
                }
            }
        }

        let mut probes: Vec<Vec2> = Vec::with_capacity(raw_probes.len().min(16));
        if let Some(p0) = probe {
            probes.push(p0);
        }
        let step = (raw_probes.len() / 16).max(1);
        for p in raw_probes.into_iter().step_by(step) {
            if probes.len() >= 16 {
                break;
            }
            if !probes.iter().any(|existing| existing.dist(p) <= 1e-12) {
                probes.push(p);
            }
        }
        if probe.is_none() {
            probe = probes.first().copied();
        }

        let raw_seg_count = segs.len();
        segs.sort_by(|x, y| x.min_y.total_cmp(&y.min_y));
        let mut prefix_max_y = Vec::with_capacity(segs.len());
        let mut cur_max = f64::NEG_INFINITY;
        for s in &segs {
            cur_max = cur_max.max(s.max_y);
            prefix_max_y.push(cur_max);
        }
        Self { bb, segs, prefix_max_y, raw_seg_count, probe, probes }
    }

    pub fn bounds(&self) -> Bounds2 {
        self.bb
    }

    pub fn seg_count(&self) -> usize {
        self.raw_seg_count
    }

    /// A finite interior-segment midpoint suitable for nesting checks.
    pub fn probe_point(&self) -> Option<Vec2> {
        self.probe
    }

    /// Up to 16 candidate points spread around this loop for strict nesting checks.
    pub fn probe_candidates(&self) -> &[Vec2] {
        &self.probes
    }

    /// Strict even-odd containment test for `p`, returning `None` if `p` lies within `tol` of
    /// any segment boundary of this loop, bounded by `max_steps`.
    pub fn contains_strict_counted(&self, p: Vec2, tol: f64, steps: &mut usize, max_steps: usize) -> Result<Option<bool>, BoolError> {
        if !p.is_finite() || self.segs.is_empty() || !self.bb.expand(tol).contains(p) {
            return Ok(Some(false));
        }
        let hi = self.segs.partition_point(|s| s.min_y <= p.y + tol);
        for idx in (0..hi).rev() {
            if self.prefix_max_y.get(idx).is_some_and(|&m| m < p.y - tol) {
                break;
            }
            *steps = steps.saturating_add(1);
            if *steps > max_steps {
                return Err(BoolError::TooComplex);
            }
            let Some(s) = self.segs.get(idx) else { continue };
            if s.max_y < p.y - tol || p.x < s.p0.x.min(s.p1.x) - tol && p.x < s.max_x - tol {
                continue;
            }
            if dist_to_query_seg(s, p) <= tol {
                return Ok(None);
            }
        }
        Ok(Some(self.contains_counted(p, steps, max_steps)?))
    }

    /// Exact even-odd containment test for `p` inside this single loop.
    pub fn contains(&self, p: Vec2) -> bool {
        let mut steps = 0usize;
        self.contains_counted(p, &mut steps, usize::MAX).unwrap_or(false)
    }

    fn contains_counted(&self, p: Vec2, steps: &mut usize, max_steps: usize) -> Result<bool, BoolError> {
        if !p.is_finite() || self.segs.is_empty() || !self.bb.contains(p) {
            return Ok(false);
        }
        let hi = self.segs.partition_point(|s| s.min_y <= p.y);
        let mut inside = false;
        for idx in (0..hi).rev() {
            if self.prefix_max_y.get(idx).is_some_and(|&m| m < p.y) {
                break;
            }
            *steps = steps.saturating_add(1);
            if *steps > max_steps {
                return Err(BoolError::TooComplex);
            }
            let Some(s) = self.segs.get(idx) else { continue };
            if s.max_y < p.y || s.max_x < p.x {
                continue;
            }
            let crosses_y = (s.p0.y <= p.y && s.p1.y > p.y) || (s.p1.y <= p.y && s.p0.y > p.y);
            if !crosses_y {
                continue;
            }
            let x_hit = match s.kind {
                QuerySegKind::Line => {
                    let dy = s.p1.y - s.p0.y;
                    if dy.abs() <= 1e-300 {
                        continue;
                    }
                    s.p0.x + (p.y - s.p0.y) * (s.p1.x - s.p0.x) / dy
                }
                QuerySegKind::Arc(arc) => {
                    let dy = p.y - arc.center.y;
                    let dx = (arc.radius * arc.radius - dy * dy).max(0.0).sqrt();
                    let right = (s.p0.x - arc.center.x) + (s.p1.x - arc.center.x) >= 0.0;
                    if right { arc.center.x + dx } else { arc.center.x - dx }
                }
                QuerySegKind::ShallowArc { bulge, ccw } => {
                    let chord = s.p1 - s.p0;
                    let len = chord.len();
                    if len <= 1e-300 {
                        continue;
                    }
                    let w = 0.5 * len;
                    let mut lo = -w;
                    let mut hi = w;
                    let f0 = s.p0.y - p.y;
                    for _ in 0..54 {
                        let mid = 0.5 * (lo + hi);
                        if mid == lo || mid == hi {
                            break;
                        }
                        let (pt, _) = eval_shallow_arc(s.p0, s.p1, bulge, ccw, mid);
                        let fm = pt.y - p.y;
                        if fm == 0.0 {
                            lo = mid;
                            hi = mid;
                            break;
                        }
                        if (f0 <= 0.0 && fm <= 0.0) || (f0 > 0.0 && fm > 0.0) {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    eval_shallow_arc(s.p0, s.p1, bulge, ccw, 0.5 * (lo + hi)).0.x
                }
            };
            if x_hit > p.x {
                inside = !inside;
            }
        }
        Ok(inside)
    }
}

/// Strips [`LoopIndex`] cuts the loops' extents into, at most.
const MAX_STRIPS: usize = 256;

/// Loops by the strips across their longer extent that they reach into, so that finding which hold a
/// point looks at those near it only.
struct LoopIndex {
    loops: Vec<LoopQuery>,
    strips: Vec<Vec<usize>>,
    bb: Bounds2,
}

impl LoopIndex {
    fn new(loops: &[Polyline]) -> Self {
        let loops: Vec<LoopQuery> = loops.iter().map(LoopQuery::new).collect();
        let bb = loops.iter().fold(Bounds2::EMPTY, |bb, q| bb.union(&q.bb));
        let mut index = Self { strips: vec![Vec::new(); loops.len().clamp(1, MAX_STRIPS)], bb, loops: Vec::new() };
        for (i, q) in loops.iter().enumerate().filter(|(_, q)| !q.segs.is_empty()) {
            let (from, to) = (index.strip(q.bb.min), index.strip(q.bb.max));
            for strip in index.strips.iter_mut().take(to + 1).skip(from) {
                strip.push(i);
            }
        }
        index.loops = loops;
        index
    }

    /// The strip `p` lies in; never a lower one for a point further along.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss, reason = "Clamped to the strips there are.")]
    fn strip(&self, p: Vec2) -> usize {
        let last = self.strips.len() - 1;
        let (at, extent) =
            if self.bb.width() > self.bb.height() { (p.x - self.bb.min.x, self.bb.width()) } else { (p.y - self.bb.min.y, self.bb.height()) };
        ((at / extent * self.strips.len() as f64) as usize).min(last)
    }

    /// Whether `p` is inside an odd number of the loops, `skip` left out.
    fn contains(&self, p: Vec2, skip: Option<usize>, steps: &mut usize) -> Result<bool, BoolError> {
        let mut inside = false;
        for &i in self.strips.get(self.strip(p)).into_iter().flatten() {
            if skip != Some(i)
                && let Some(q) = self.loops.get(i)
            {
                inside ^= q.contains_counted(p, steps, MAX_CLASSIFY_STEPS)?;
            }
        }
        Ok(inside)
    }
}

fn build_query_loops(loops: &[Polyline]) -> Vec<LoopQuery> {
    loops.iter().map(LoopQuery::new).filter(|q| !q.segs.is_empty()).collect()
}

fn point_in_query_loops(qloops: &[LoopQuery], p: Vec2, steps: &mut usize, max_steps: usize) -> Result<bool, BoolError> {
    if !p.is_finite() {
        return Ok(false);
    }
    let mut inside = false;
    for q in qloops {
        if q.contains_counted(p, steps, max_steps)? {
            inside = !inside;
        }
    }
    Ok(inside)
}

/// Exact even-odd containment test for a point inside closed line+arc loops.
pub fn point_in_loops(loops: &[Polyline], p: Vec2) -> bool {
    if !p.is_finite() || !all_finite(loops) {
        return false;
    }
    let qloops = build_query_loops(loops);
    let mut steps = 0usize;
    point_in_query_loops(&qloops, p, &mut steps, usize::MAX).unwrap_or(false)
}

fn extract_presplit_segments(loops: &[Polyline], tol: f64, out: &mut Vec<Segment>) -> Result<(), BoolError> {
    for poly in loops {
        let closed_poly = Polyline { vertices: poly.vertices.clone(), closed: true };
        let segs = closed_poly.segments();
        let has_non_deg = segs.iter().any(|s| s.len() > 0.0);
        let mut pushed_for_loop = 0usize;
        for seg in segs {
            if seg.len() <= tol {
                continue;
            }
            match seg {
                Segment::Line(_) => {
                    if out.len() >= MAX_INPUT_SEGMENTS {
                        return Err(BoolError::TooComplex);
                    }
                    out.push(seg);
                    pushed_for_loop += 1;
                }
                Segment::Arc { arc, ccw } => {
                    let sweep = arc.sweep();
                    let parts = if sweep > 1.5 * PI {
                        3
                    } else if sweep > 0.98 * PI {
                        2
                    } else {
                        1
                    };
                    if out.len() + parts > MAX_INPUT_SEGMENTS {
                        return Err(BoolError::TooComplex);
                    }
                    if parts == 1 {
                        out.push(seg);
                    } else {
                        let pf = f64::from(u32::try_from(parts).unwrap_or(2));
                        let ts: Vec<f64> = (0..=parts).map(|i| f64::from(u32::try_from(i).unwrap_or(0)) / pf).collect();
                        out.extend(split_arc_by_ts(arc, ccw, &ts));
                    }
                    pushed_for_loop += parts;
                }
            }
        }
        if has_non_deg && pushed_for_loop == 0 {
            return Err(BoolError::TooComplex);
        }
    }
    Ok(())
}

fn param_on_segment(seg: &Segment, p: Vec2, tol: f64) -> Option<f64> {
    match seg {
        Segment::Line(l) => {
            let len = l.len();
            if len <= tol {
                return None;
            }
            let t = l.param_of(p);
            let pad = (tol / len).min(0.25);
            if t < -pad || t > 1.0 + pad {
                return None;
            }
            let tc = t.clamp(0.0, 1.0);
            (l.at(tc).dist(p) <= tol).then_some(tc)
        }
        Segment::Arc { arc, ccw } => {
            if (p.dist(arc.center) - arc.radius).abs() > tol || arc.radius <= tol {
                return None;
            }
            let sweep = arc.sweep();
            let ang_pad = (tol / arc.radius).min(0.25);
            let d = norm_angle(arc.center.angle_to(p) - arc.start);
            let t_ccw = if d <= sweep {
                d / sweep
            } else if d >= TAU - ang_pad {
                0.0
            } else if d - sweep <= ang_pad {
                1.0
            } else {
                return None;
            };
            let tc = t_ccw.clamp(0.0, 1.0);
            Some(if *ccw { tc } else { 1.0 - tc })
        }
    }
}

fn split_segment_interval(seg: &Segment, t0: f64, t1: f64, tol: f64) -> Option<Segment> {
    if t1 - t0 <= 1e-11 {
        return None;
    }
    let piece = match *seg {
        Segment::Line(l) => Segment::Line(Line::new(l.at(t0), l.at(t1))),
        Segment::Arc { arc, ccw } => {
            let sweep = arc.sweep();
            let (u0, u1) = if ccw { (t0, t1) } else { (1.0 - t1, 1.0 - t0) };
            let a0 = arc.start + sweep * u0;
            let a1 = arc.start + sweep * u1;
            let sub_sweep = ccw_diff(a0, a1);
            if sub_sweep <= 1e-12 || sub_sweep * arc.radius <= tol {
                return None;
            }
            Segment::Arc { arc: Arc::new(arc.center, arc.radius, a0, a1), ccw }
        }
    };
    (piece.len() > tol).then_some(piece)
}

fn ccw_diff(start: f64, end: f64) -> f64 {
    let d = norm_angle(end - start);
    if d >= TAU - 1e-12 { 0.0 } else { d }
}

fn push_split(splits: &mut [Vec<f64>], total_splits: &mut usize, idx: usize, t: f64) -> Result<(), BoolError> {
    if t <= 1e-12 || t >= 1.0 - 1e-12 {
        return Ok(());
    }
    *total_splits += 1;
    if *total_splits > MAX_PENDING_SPLITS {
        return Err(BoolError::TooComplex);
    }
    if let Some(v) = splits.get_mut(idx) {
        v.push(t);
    }
    Ok(())
}

fn collect_split_params(segs: &[Segment], tol: f64) -> Result<Vec<Vec<f64>>, BoolError> {
    let n = segs.len();
    let boxes: Vec<Bounds2> = segs.iter().map(|s| s.bounds().expand(tol * 2.0)).collect();
    let mut splits = vec![vec![0.0_f64, 1.0_f64]; n];
    let mut tests = 0usize;
    let mut total_splits = 0usize;

    let mut test_pair = |i: usize, j: usize| -> Result<(), BoolError> {
        let (Some(si), Some(sj)) = (segs.get(i), segs.get(j)) else { return Ok(()) };
        let (Some(bi), Some(bj)) = (boxes.get(i), boxes.get(j)) else { return Ok(()) };
        if !bi.intersects(bj) {
            return Ok(());
        }
        tests += 1;
        if tests > MAX_PAIR_TESTS {
            return Err(BoolError::TooComplex);
        }
        for hit in intersect_segments(si, sj) {
            if let Some(ti) = param_on_segment(si, hit, tol * 4.0) {
                push_split(&mut splits, &mut total_splits, i, ti)?;
            }
            if let Some(tj) = param_on_segment(sj, hit, tol * 4.0) {
                push_split(&mut splits, &mut total_splits, j, tj)?;
            }
        }
        for pt in [si.start(), si.end()] {
            if let Some(tj) = param_on_segment(sj, pt, tol * 2.0) {
                push_split(&mut splits, &mut total_splits, j, tj)?;
            }
        }
        for pt in [sj.start(), sj.end()] {
            if let Some(ti) = param_on_segment(si, pt, tol * 2.0) {
                push_split(&mut splits, &mut total_splits, i, ti)?;
            }
        }
        Ok(())
    };

    if n <= 96 {
        for i in 0..n {
            for j in (i + 1)..n {
                test_pair(i, j)?;
            }
        }
    } else {
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| {
            let ma = boxes.get(a).map_or(0.0, |r| r.min.x);
            let mb = boxes.get(b).map_or(0.0, |r| r.min.x);
            ma.total_cmp(&mb)
        });
        for pos in 0..n {
            let Some(&i) = order.get(pos) else { continue };
            let Some(bi) = boxes.get(i) else { continue };
            for &j in order.iter().skip(pos + 1) {
                let Some(bj) = boxes.get(j) else { continue };
                if bj.min.x > bi.max.x {
                    break;
                }
                test_pair(i, j)?;
            }
        }
    }

    for (seg, ts) in segs.iter().zip(&mut splits) {
        ts.sort_by(f64::total_cmp);
        let len = seg.len().max(tol);
        let t_eps = (tol / len).max(1e-11);
        let mut dedup: Vec<f64> = Vec::with_capacity(ts.len());
        for &t in ts.iter() {
            if dedup.last().is_none_or(|&prev| (t - prev) > t_eps && seg.at(t).dist(seg.at(prev)) > tol) {
                dedup.push(t);
            }
        }
        if dedup.last().is_none_or(|&last| (1.0 - last) > 1e-12) {
            if dedup.len() >= 2 && seg.at(1.0).dist(seg.at(*dedup.last().unwrap_or(&0.0))) <= tol {
                if let Some(last) = dedup.last_mut() {
                    *last = 1.0;
                }
            } else {
                dedup.push(1.0);
            }
        }
        *ts = dedup;
    }
    Ok(splits)
}

#[expect(clippy::cast_possible_truncation, reason = "Quantized vertex bin coordinates are centered on a bounded drawing region.")]
fn cell_bin(p: Vec2, q: f64) -> (i64, i64) {
    ((p.x / q).round() as i64, (p.y / q).round() as i64)
}

struct VertexWelder {
    verts: Vec<Vec2>,
    bins: HashMap<(i64, i64), Vec<usize>>,
    q: f64,
    tol: f64,
}

impl VertexWelder {
    fn new(tol: f64) -> Self {
        Self { verts: Vec::new(), bins: HashMap::new(), q: (tol * 2.0).max(1e-12), tol }
    }

    fn snap(&mut self, p: Vec2) -> usize {
        let (bx, by) = cell_bin(p, self.q);
        let mut best: Option<(f64, usize)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                let Some(list) = self.bins.get(&(bx + dx, by + dy)) else { continue };
                for &idx in list {
                    let Some(&vp) = self.verts.get(idx) else { continue };
                    let d = vp.dist(p);
                    if d <= self.tol && best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, idx));
                    }
                }
            }
        }
        if let Some((_, idx)) = best {
            return idx;
        }
        let idx = self.verts.len();
        self.verts.push(p);
        self.bins.entry((bx, by)).or_default().push(idx);
        idx
    }
}

fn reanchor_segment(u_pt: Vec2, v_pt: Vec2, seg: &Segment, tol: f64) -> Option<Segment> {
    if u_pt.near(v_pt, tol) {
        return None;
    }
    match *seg {
        Segment::Line(_) => Some(Segment::Line(Line::new(u_pt, v_pt))),
        Segment::Arc { arc, ccw } => {
            let signed_sweep = if ccw { arc.sweep() } else { -arc.sweep() };
            let bulge = arc_to_bulge(signed_sweep);
            if let Some((new_arc, new_ccw)) = bulge_to_arc(u_pt, v_pt, bulge) {
                Some(Segment::Arc { arc: new_arc, ccw: new_ccw })
            } else {
                Some(Segment::Line(Line::new(u_pt, v_pt)))
            }
        }
    }
}

#[derive(Clone, Copy)]
struct ArrEdge {
    u: usize,
    v: usize,
    seg: Segment, // oriented u -> v
    bb: Bounds2,
}

#[derive(Clone, Copy)]
struct HalfEdge {
    from: usize,
    to: usize,
    seg: Segment, // oriented from -> to
    used: bool,
}

impl HalfEdge {
    fn curvature_start(&self) -> f64 {
        match self.seg {
            Segment::Line(_) => 0.0,
            Segment::Arc { arc, ccw } => {
                if arc.radius <= 1e-12 {
                    0.0
                } else if ccw {
                    1.0 / arc.radius
                } else {
                    -1.0 / arc.radius
                }
            }
        }
    }

    fn curvature_end(&self) -> f64 {
        self.curvature_start()
    }
}

fn point_seg_dist(p: Vec2, seg: &Segment) -> f64 {
    seg.closest(p).dist(p)
}

fn eval_op(in_a: bool, in_b: bool, op: BoolOp) -> bool {
    match op {
        BoolOp::Union => in_a || in_b,
        BoolOp::Subtract => in_a && !in_b,
        BoolOp::Intersect => in_a && in_b,
    }
}

fn rank_cw(dir: Vec2, curv: f64, d_ref: Vec2, c_ref: f64) -> (u8, f64, f64) {
    if dir.dist(d_ref) <= 1e-7 {
        if curv <= c_ref { (0, 0.0, -curv) } else { (2, 0.0, -curv) }
    } else {
        let cw = norm_angle(dir.cross(d_ref).atan2(dir.dot(d_ref)));
        (1, cw, -curv)
    }
}

fn closer_cw(a_dir: Vec2, a_curv: f64, b_dir: Vec2, b_curv: f64, d_ref: Vec2, c_ref: f64) -> bool {
    let (ra, cwa, ka) = rank_cw(a_dir, a_curv, d_ref, c_ref);
    let (rb, cwb, kb) = rank_cw(b_dir, b_curv, d_ref, c_ref);
    if ra != rb {
        return ra < rb;
    }
    if ra == 1 && (a_dir.cross(b_dir).abs() > 1e-7 || a_dir.dot(b_dir) < 0.0) {
        return cwa < cwb;
    }
    ka < kb
}

fn merge_pair(prev: Segment, seg: Segment, tol: f64) -> Option<Segment> {
    match (prev, seg) {
        (Segment::Line(l1), Segment::Line(l2)) => {
            let d1 = l1.dir();
            let d2 = l2.dir();
            (d1.cross(d2).abs() <= 1e-9 && d1.dot(d2) > 0.0 && l1.b.near(l2.a, tol * 4.0)).then(|| Segment::Line(Line::new(l1.a, l2.b)))
        }
        (Segment::Arc { arc: a1, ccw: c1 }, Segment::Arc { arc: a2, ccw: c2 }) if c1 == c2 => {
            let same_circle = a1.center.near(a2.center, tol * 8.0) && (a1.radius - a2.radius).abs() <= tol * 8.0;
            let s_sum = a1.sweep() + a2.sweep();
            if same_circle && s_sum <= PI + 1e-6 && prev.end().near(seg.start(), tol * 4.0) {
                let (start_ang, end_ang) = if c1 { (a1.start, a1.start + s_sum) } else { (a2.start, a2.start + s_sum) };
                Some(Segment::Arc { arc: Arc::new(a1.center, a1.radius, start_ang, end_ang), ccw: c1 })
            } else {
                None
            }
        }
        _ => None,
    }
}

fn simplify_loop(segs: Vec<Segment>, tol: f64) -> Polyline {
    if segs.is_empty() {
        return Polyline::default();
    }
    let mut merged: Vec<Segment> = Vec::with_capacity(segs.len());
    for seg in segs {
        match merged.last_mut().and_then(|prev| merge_pair(*prev, seg, tol).map(|m| (prev, m))) {
            Some((prev, m)) => *prev = m,
            None => merged.push(seg),
        }
    }
    if merged.len() >= 2
        && let (Some(&last), Some(&first)) = (merged.last(), merged.first())
        && let Some(m) = merge_pair(last, first, tol)
    {
        if let Some(f) = merged.first_mut() {
            *f = m;
        }
        merged.pop();
    }

    let vertices = merged
        .iter()
        .map(|s| match *s {
            Segment::Line(l) => PolyVertex::new(l.a),
            Segment::Arc { arc, ccw } => {
                let signed = if ccw { arc.sweep() } else { -arc.sweep() };
                PolyVertex::with_bulge(s.start(), arc_to_bulge(signed))
            }
        })
        .collect();
    Polyline { vertices, closed: true }
}

/// The pieces the loops cut each other into, how many points they join, and the most area that joining points and edges
/// closer than `tol` can have added or taken.
fn build_arrangement(a_shifted: &[Polyline], b_shifted: &[Polyline], tol: f64) -> Result<(Vec<ArrEdge>, usize, f64), BoolError> {
    let mut segs = Vec::new();
    extract_presplit_segments(a_shifted, tol, &mut segs)?;
    extract_presplit_segments(b_shifted, tol, &mut segs)?;
    if segs.is_empty() {
        return Ok((Vec::new(), 0, 0.0));
    }

    let split_params = collect_split_params(&segs, tol)?;
    let mut raw_pieces = Vec::new();
    for (seg, ts) in segs.iter().zip(&split_params) {
        for w in ts.windows(2) {
            let (Some(&t0), Some(&t1)) = (w.first(), w.get(1)) else { continue };
            if let Some(piece) = split_segment_interval(seg, t0, t1, tol) {
                if raw_pieces.len() >= MAX_SUB_SEGMENTS {
                    return Err(BoolError::TooComplex);
                }
                raw_pieces.push(piece);
            }
        }
    }

    let mut welder = VertexWelder::new(tol);
    let mut bucket_map: HashMap<(usize, usize), Vec<ArrEdge>> = HashMap::new();
    let mut arr_edges: Vec<ArrEdge> = Vec::new();
    let mut lost = 0.0;
    // Smaller moves are rounding.
    let moved = |from: &Segment, to: &Segment| {
        let far = [0.0, 0.5, 1.0].iter().map(|&t| from.at(t).dist(to.at(t))).fold(0.0, f64::max);
        if far > tol * 1e-3 { far * from.len() } else { 0.0 }
    };

    for piece in raw_pieces {
        let u = welder.snap(piece.start());
        let v = welder.snap(piece.end());
        if u == v {
            continue;
        }
        let (Some(&pu), Some(&pv)) = (welder.verts.get(u), welder.verts.get(v)) else { continue };
        let Some(snapped) = reanchor_segment(pu, pv, &piece, tol) else { continue };
        let canon = if u < v {
            ArrEdge { u, v, seg: snapped, bb: snapped.bounds() }
        } else {
            let rev = snapped.reversed();
            ArrEdge { u: v, v: u, seg: rev, bb: rev.bounds() }
        };
        let piece = if u < v { piece } else { piece.reversed() };
        let list = bucket_map.entry((canon.u, canon.v)).or_default();
        if let Some(existing) = list.iter().find(|existing| edges_duplicate(&existing.seg, &canon.seg, tol)) {
            lost += moved(&piece, &existing.seg);
            continue;
        }
        lost += moved(&piece, &canon.seg);
        list.push(canon);
        arr_edges.push(canon);
    }

    Ok((arr_edges, welder.verts.len(), lost))
}

fn edges_duplicate(a: &Segment, b: &Segment, tol: f64) -> bool {
    match (a, b) {
        (Segment::Line(_), Segment::Line(_)) => true,
        (Segment::Arc { ccw: ca, .. }, Segment::Arc { ccw: cb, .. }) => {
            if ca != cb {
                return false;
            }
            let chord_mid_a = a.start().mid(a.end());
            let chord_mid_b = b.start().mid(b.end());
            let sag_min = a.at(0.5).dist(chord_mid_a).min(b.at(0.5).dist(chord_mid_b));
            let dup_tol = (tol * 4.0).min(0.25 * sag_min.max(tol * 1e-3));
            a.at(0.5).dist(b.at(0.5)) <= dup_tol
        }
        _ => false,
    }
}

fn classify_half_edges(
    arr_edges: &[ArrEdge],
    vertex_count: usize,
    a_shifted: &[Polyline],
    b_shifted: &[Polyline],
    op: BoolOp,
    scale: f64,
) -> Result<(Vec<HalfEdge>, Vec<Vec<usize>>), BoolError> {
    let in_a = LoopIndex::new(a_shifted);
    let in_b = LoopIndex::new(b_shifted);
    let mut half_edges: Vec<HalfEdge> = Vec::new();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); vertex_count];

    let mut x_order: Vec<usize> = (0..arr_edges.len()).collect();
    x_order.sort_by(|&i, &j| {
        let ax = arr_edges.get(i).map_or(0.0, |e| e.bb.min.x);
        let bx = arr_edges.get(j).map_or(0.0, |e| e.bb.min.x);
        ax.total_cmp(&bx)
    });
    let mut prefix_max_x = Vec::with_capacity(x_order.len());
    let mut cur_max_x = f64::NEG_INFINITY;
    for &i in &x_order {
        cur_max_x = cur_max_x.max(arr_edges.get(i).map_or(f64::NEG_INFINITY, |e| e.bb.max.x));
        prefix_max_x.push(cur_max_x);
    }
    let mut steps = 0usize;

    for (idx, edge) in arr_edges.iter().enumerate() {
        let m = edge.seg.at(0.5);
        let mut cap = (0.1 * edge.seg.len()).min(scale * 1e-4);
        if let Segment::Arc { arc, .. } = edge.seg {
            cap = cap.min(0.1 * arc.radius);
        }
        let mut d_min = cap * 4.0;
        let hi = x_order.partition_point(|&k| arr_edges.get(k).is_some_and(|e| e.bb.min.x <= m.x + d_min));
        for pos in (0..hi).rev() {
            if prefix_max_x.get(pos).is_some_and(|&mx| mx < m.x - d_min) {
                break;
            }
            steps = steps.saturating_add(1);
            if steps > MAX_CLASSIFY_STEPS {
                return Err(BoolError::TooComplex);
            }
            let Some(&other_idx) = x_order.get(pos) else { continue };
            if other_idx == idx {
                continue;
            }
            let Some(other) = arr_edges.get(other_idx) else { continue };
            if other.bb.max.x < m.x - d_min || other.bb.min.y > m.y + d_min || other.bb.max.y < m.y - d_min {
                continue;
            }
            d_min = d_min.min(point_seg_dist(m, &other.seg));
        }

        let eps_probe = (0.25 * d_min).min(cap);
        if !(eps_probe > 0.0 && eps_probe.is_finite()) {
            return Err(BoolError::TooComplex);
        }
        let n_left = edge.seg.tangent(0.5).perp();
        let p_left = m + n_left * eps_probe;
        let p_right = m - n_left * eps_probe;
        let keep_left = eval_op(in_a.contains(p_left, None, &mut steps)?, in_b.contains(p_left, None, &mut steps)?, op);
        let keep_right = eval_op(in_a.contains(p_right, None, &mut steps)?, in_b.contains(p_right, None, &mut steps)?, op);

        if keep_left && !keep_right {
            let hid = half_edges.len();
            half_edges.push(HalfEdge { from: edge.u, to: edge.v, seg: edge.seg, used: false });
            if let Some(list) = adj.get_mut(edge.u) {
                list.push(hid);
            }
        } else if !keep_left && keep_right {
            let hid = half_edges.len();
            half_edges.push(HalfEdge { from: edge.v, to: edge.u, seg: edge.seg.reversed(), used: false });
            if let Some(list) = adj.get_mut(edge.v) {
                list.push(hid);
            }
        }
    }

    Ok((half_edges, adj))
}

fn trace_kept_loops(mut half_edges: Vec<HalfEdge>, adj: &[Vec<usize>], origin: Vec2, tol: f64) -> Result<Vec<Polyline>, BoolError> {
    let mut out_loops = Vec::new();
    let max_walk = half_edges.len().saturating_add(2);

    for start_id in 0..half_edges.len() {
        let Some(first) = half_edges.get(start_id) else { continue };
        if first.used {
            continue;
        }
        let start_v = first.from;
        let mut chain: Vec<Segment> = Vec::new();
        let mut cur_id = start_id;
        let mut closed_ok = false;

        for _ in 0..max_walk {
            let (cur_to, cur_seg, cur_c_end) = {
                let Some(he) = half_edges.get_mut(cur_id) else {
                    return Err(BoolError::TooComplex);
                };
                if he.used {
                    return Err(BoolError::TooComplex);
                }
                he.used = true;
                (he.to, he.seg, he.curvature_end())
            };
            chain.push(cur_seg);
            if cur_to == start_v {
                closed_ok = true;
                break;
            }
            let d_in_rev = -cur_seg.tangent(1.0);
            let c_in_rev = -cur_c_end;
            let Some(cands) = adj.get(cur_to) else {
                return Err(BoolError::TooComplex);
            };
            let mut best_next: Option<usize> = None;
            for &cand_id in cands {
                let Some(cand) = half_edges.get(cand_id) else { continue };
                if cand.used {
                    continue;
                }
                let cand_dir = cand.seg.tangent(0.0);
                let cand_curv = cand.curvature_start();
                let replace = match best_next.and_then(|id| half_edges.get(id)) {
                    None => true,
                    Some(prev) => closer_cw(cand_dir, cand_curv, prev.seg.tangent(0.0), prev.curvature_start(), d_in_rev, c_in_rev),
                };
                if replace {
                    best_next = Some(cand_id);
                }
            }
            let Some(next_id) = best_next else {
                return Err(BoolError::TooComplex);
            };
            cur_id = next_id;
        }

        if !closed_ok || chain.is_empty() {
            return Err(BoolError::TooComplex);
        }
        let poly = simplify_loop(chain, tol);
        if poly.vertices.len() >= 2 && poly.area().abs() > tol * tol {
            if out_loops.len() >= MAX_OUTPUT_LOOPS {
                return Err(BoolError::TooComplex);
            }
            out_loops.push(Polyline { vertices: poly.vertices.into_iter().map(|v| PolyVertex { p: v.p + origin, ..v }).collect(), closed: true });
        }
    }

    Ok(out_loops)
}

fn find_root(parent: &mut [usize], mut x: usize) -> usize {
    while let Some(&p) = parent.get(x) {
        if p == x {
            break;
        }
        let gp = parent.get(p).copied().unwrap_or(p);
        if let Some(slot) = parent.get_mut(x) {
            *slot = gp;
        }
        x = p;
    }
    x
}

fn union_sets(parent: &mut [usize], a: usize, b: usize) {
    let ra = find_root(parent, a);
    let rb = find_root(parent, b);
    if ra != rb
        && let Some(slot) = parent.get_mut(rb)
    {
        *slot = ra;
    }
}

fn cluster_loops(a: &[Polyline], b: &[Polyline]) -> Vec<(Vec<Polyline>, Vec<Polyline>)> {
    let total = a.len() + b.len();
    let boxes: Vec<Bounds2> = a
        .iter()
        .chain(b.iter())
        .map(|l| {
            let bb = l.bounds();
            let pad = bb.width().max(bb.height()).max(1.0) * 1e-7;
            if bb.is_empty() { bb } else { bb.expand(pad) }
        })
        .collect();
    let mut parent: Vec<usize> = (0..total).collect();
    let mut order: Vec<usize> = (0..total).collect();
    order.sort_by(|&i, &j| {
        let ax = boxes.get(i).map_or(0.0, |bb| bb.min.x);
        let bx = boxes.get(j).map_or(0.0, |bb| bb.min.x);
        ax.total_cmp(&bx)
    });
    for pos in 0..order.len() {
        let Some(&i) = order.get(pos) else { continue };
        let Some(bi) = boxes.get(i) else { continue };
        if bi.is_empty() {
            continue;
        }
        for &j in order.iter().skip(pos + 1) {
            let Some(bj) = boxes.get(j) else { continue };
            if bj.is_empty() {
                continue;
            }
            if bj.min.x > bi.max.x {
                break;
            }
            if bi.intersects(bj) {
                union_sets(&mut parent, i, j);
            }
        }
    }

    let mut groups: HashMap<usize, usize> = HashMap::new();
    let mut clusters: Vec<(Vec<Polyline>, Vec<Polyline>)> = Vec::new();
    for (idx, poly) in a.iter().chain(b.iter()).enumerate() {
        let root = find_root(&mut parent, idx);
        let gidx = if let Some(&existing) = groups.get(&root) {
            existing
        } else {
            let next = clusters.len();
            groups.insert(root, next);
            clusters.push((Vec::new(), Vec::new()));
            next
        };
        if let Some(pair) = clusters.get_mut(gidx) {
            if idx < a.len() {
                pair.0.push(poly.clone());
            } else {
                pair.1.push(poly.clone());
            }
        }
    }
    clusters
}

/// Compute exact 2D boolean combination of two line+arc closed loop sets.
pub fn boolean_regions(a: &[Polyline], b: &[Polyline], op: BoolOp) -> Result<Vec<Polyline>, BoolError> {
    if !all_finite(a) || !all_finite(b) {
        return Err(BoolError::NonFinite);
    }
    if a.is_empty() && b.is_empty() {
        return Ok(Vec::new());
    }
    if a.is_empty() {
        return match op {
            BoolOp::Union if b.len() > MAX_OUTPUT_LOOPS => Err(BoolError::TooComplex),
            BoolOp::Union => Ok(b.to_vec()),
            BoolOp::Subtract | BoolOp::Intersect => Ok(Vec::new()),
        };
    }
    if b.is_empty() {
        return match op {
            BoolOp::Union | BoolOp::Subtract if a.len() > MAX_OUTPUT_LOOPS => Err(BoolError::TooComplex),
            BoolOp::Union | BoolOp::Subtract => Ok(a.to_vec()),
            BoolOp::Intersect => Ok(Vec::new()),
        };
    }

    let total_raw_segs: usize = a.iter().chain(b.iter()).map(|l| l.vertices.len()).sum();
    if total_raw_segs > MAX_INPUT_SEGMENTS {
        return Err(BoolError::TooComplex);
    }

    let clusters = cluster_loops(a, b);
    let mut out = Vec::new();
    for (ca, cb) in clusters {
        if cb.is_empty() {
            if matches!(op, BoolOp::Union | BoolOp::Subtract) {
                if out.len() + ca.len() > MAX_OUTPUT_LOOPS {
                    return Err(BoolError::TooComplex);
                }
                out.extend(ca);
            }
            continue;
        }
        if ca.is_empty() {
            if matches!(op, BoolOp::Union) {
                if out.len() + cb.len() > MAX_OUTPUT_LOOPS {
                    return Err(BoolError::TooComplex);
                }
                out.extend(cb);
            }
            continue;
        }

        let Some((origin, scale, tol)) = cluster_frame(ca.iter().chain(cb.iter())) else { continue };

        let a_shifted = shift_loops(&ca, -origin);
        let b_shifted = shift_loops(&cb, -origin);
        let (arr_edges, vertex_count, _) = build_arrangement(&a_shifted, &b_shifted, tol)?;
        if arr_edges.is_empty() {
            continue;
        }
        let (half_edges, adj) = classify_half_edges(&arr_edges, vertex_count, &a_shifted, &b_shifted, op, scale)?;
        let res = trace_kept_loops(half_edges, &adj, origin, tol)?;
        if out.len() + res.len() > MAX_OUTPUT_LOOPS {
            return Err(BoolError::TooComplex);
        }
        out.extend(res);
    }
    Ok(out)
}

/// The area inside an odd number of `loops`, as a hatch fills them: they may overlap, share edges
/// and cross each other or themselves, and arcs are measured as arcs. The pieces the loops cut each
/// other into are added up by which side of each is inside. [`BoolError::TooComplex`] past the
/// limits of [`boolean_regions`], when the pieces found don't close, and when loops are so thin for their length that joining
/// points as close as rounding puts them could change the area.
pub fn even_odd_area(loops: &[Polyline]) -> Result<f64, BoolError> {
    if !all_finite(loops) {
        return Err(BoolError::NonFinite);
    }
    let clusters = cluster_loops(loops, &[]);
    // Together they may take the work of one cluster of the most segments.
    let work = clusters.iter().map(|(c, _)| c.iter().map(|l| l.vertices.len()).sum::<usize>()).map(|n| n.saturating_mul(n));
    if work.fold(0, usize::saturating_add) > MAX_INPUT_SEGMENTS * MAX_INPUT_SEGMENTS {
        return Err(BoolError::TooComplex);
    }
    let (mut total, mut lost) = (0.0, 0.0);
    for (cluster, _) in clusters {
        let Some((origin, scale, tol)) = cluster_frame(cluster.iter()) else { continue };
        let shifted = shift_loops(&cluster, -origin);
        let (edges, vertex_count, moved) = build_arrangement(&shifted, &[], tol)?;
        if !loops_meet(&shifted, &edges, vertex_count) {
            total += nested_area(&shifted)?;
            continue;
        }
        lost += moved;
        let (sides, _) = classify_half_edges(&edges, vertex_count, &shifted, &[], BoolOp::Union, scale)?;
        // As many pieces must arrive at each point as leave it, or the area between them is not known.
        let mut open = vec![0_i64; vertex_count];
        for e in &sides {
            for (at, step) in [(e.from, 1), (e.to, -1)] {
                if let Some(n) = open.get_mut(at) {
                    *n += step;
                }
            }
            total += area_under(&e.seg);
        }
        if open.iter().any(|n| *n != 0) {
            return Err(BoolError::TooComplex);
        }
    }
    if lost > total.abs() * 1e-6 { Err(BoolError::TooComplex) } else { Ok(total) }
}

/// Whether loops touch, share an edge or cross, themselves or each other: then other than two
/// pieces meet somewhere, or a piece that repeats another was dropped and the rest are shorter than
/// the loops.
fn loops_meet(loops: &[Polyline], edges: &[ArrEdge], vertex_count: usize) -> bool {
    let mut ends = vec![0_usize; vertex_count];
    for v in edges.iter().flat_map(|e| [e.u, e.v]) {
        if let Some(n) = ends.get_mut(v) {
            *n += 1;
        }
    }
    let (drawn, kept): (f64, f64) = (loops.iter().map(Polyline::len).sum(), edges.iter().map(|e| e.seg.len()).sum());
    ends.iter().any(|n| *n != 2) || kept < drawn * (1.0 - 1e-9)
}

/// [`even_odd_area`] of loops that don't meet: a loop inside an odd number of others is a hole.
fn nested_area(loops: &[Polyline]) -> Result<f64, BoolError> {
    let index = LoopIndex::new(loops);
    let mut steps = 0usize;
    let mut total = 0.0;
    for (i, l) in loops.iter().enumerate() {
        let Some(on) = l.vertices.first() else { continue };
        let hole = index.contains(on.p, Some(i), &mut steps)?;
        total += if hole { -l.area().abs() } else { l.area().abs() };
    }
    Ok(total)
}

/// What a segment adds to the area of a loop it is part of: the triangle from the origin to its
/// chord and, for an arc, what lies between the chord and the arc.
fn area_under(seg: &Segment) -> f64 {
    let (a, b) = (seg.start(), seg.end());
    let cap = match *seg {
        Segment::Line(_) => 0.0,
        Segment::Arc { arc, ccw } => circular_cap_area(a, b, arc, ccw),
    };
    a.cross(b) / 2.0 + cap
}

/// Where a cluster's own coordinates start, its size, and the distance within which two of its
/// points are one. `None` for a cluster without points.
fn cluster_frame<'a>(loops: impl Iterator<Item = &'a Polyline>) -> Option<(Vec2, f64, f64)> {
    let bb = loops.fold(Bounds2::EMPTY, |bb, l| bb.union(&l.bounds()));
    if bb.is_empty() {
        return None;
    }
    let scale = bb.width().max(bb.height()).max(1.0);
    Some((bb.min, scale, (scale * 1e-9).max(1e-10)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Polyline {
        Polyline::from_points(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)], true)
    }

    fn circle_poly(c: Vec2, r: f64) -> Polyline {
        let p0 = c + Vec2::new(r, 0.0);
        let p1 = c + Vec2::new(-r, 0.0);
        Polyline { vertices: vec![PolyVertex::with_bulge(p0, 1.0), PolyVertex::with_bulge(p1, 1.0)], closed: true }
    }

    fn total_area(loops: &[Polyline]) -> f64 {
        loops.iter().map(Polyline::area).sum()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6 * b.abs().max(1.0)
    }

    #[test]
    fn even_odd_area_of_loops_that_cross() {
        let area = |loops: &[Polyline]| even_odd_area(loops).unwrap();
        // The part two loops share is left out.
        assert!(near(area(&[rect(0.0, 0.0, 3.0, 3.0), rect(2.0, 1.0, 6.0, 4.0)]), 9.0 + 12.0 - 2.0 * 2.0));
        // Both halves of a bowtie count, whichever way each is wound.
        let bowtie = |mid: &[Vec2]| {
            let (a, b) = (vec![Vec2::ZERO], vec![Vec2::new(2.0, 2.0), Vec2::new(2.0, 0.0)]);
            Polyline::from_points(&[&a[..], mid, &b[..], mid, &[Vec2::new(0.0, 2.0)]].concat(), true)
        };
        assert!(near(area(&[bowtie(&[])]), 2.0));
        assert!(near(area(&[bowtie(&[Vec2::new(1.0, 1.0)])]), 2.0));
        // Discs that overlap, far from the origin: two discs without twice their lens.
        let (r, d) = (10.0_f64, 10.0_f64);
        let lens = 2.0 * r * r * (d / (2.0 * r)).acos() - 0.5 * d * (4.0 * r * r - d * d).sqrt();
        let far = Vec2::new(3e5, 4e6);
        let discs = [circle_poly(far, r), circle_poly(far + Vec2::new(d, 0.0), r)];
        assert!(near(area(&discs), 2.0 * PI * r * r - 2.0 * lens), "{}", area(&discs));
        // Loops that only nest or touch: an island against an edge, a loop next to it, one apart.
        let side_by_side = [rect(0.0, 0.0, 10.0, 10.0), rect(0.0, 4.0, 2.0, 6.0), rect(10.0, 2.0, 12.0, 6.0), circle_poly(Vec2::new(50.0, 0.0), 1.0)];
        assert!(near(area(&side_by_side), 100.0 - 4.0 + 8.0 + PI));
        // A square with 400 holes, then also a disc half over its edge, which takes away as much as it adds.
        let mut holes = vec![rect(0.0, 0.0, 100.0, 100.0)];
        holes.extend((0..400).map(|i| circle_poly(Vec2::new(f64::from(i % 20) * 4.0 + 10.0, f64::from(i / 20) * 4.0 + 10.0), 1.0)));
        assert!(near(area(&holes), 10_000.0 - 400.0 * PI), "{}", area(&holes));
        holes.push(circle_poly(Vec2::new(100.0, 50.0), 2.0));
        assert!(near(area(&holes), 10_000.0 - 400.0 * PI), "{}", area(&holes));
        // Too thin for its length to be told from a line: refused, not measured as nothing.
        assert_eq!(even_odd_area(&[rect(0.0, 0.0, 1e6, 1e-4)]), Err(BoolError::TooComplex));
        // The same loop twice encloses nothing, also when it starts elsewhere.
        let quarter =
            Polyline { vertices: (0..2).map(|i| PolyVertex::with_bulge(Vec2::new(0.0, 1.0 - 2.0 * f64::from(i)), 1.0)).collect(), closed: true };
        assert!(near(area(&[circle_poly(Vec2::ZERO, 1.0), quarter]), 0.0));
        assert!(near(area(&[rect(0.0, 0.0, 3.0, 3.0), rect(0.0, 0.0, 3.0, 3.0)]), 0.0));
    }

    #[test]
    fn overlapping_squares_union_subtract_intersect() {
        let a = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let b = vec![rect(5.0, 5.0, 15.0, 15.0)];

        let u = boolean_regions(&a, &b, BoolOp::Union).unwrap();
        assert_eq!(u.len(), 1);
        assert!(near(total_area(&u), 175.0), "union area={}", total_area(&u));

        let s = boolean_regions(&a, &b, BoolOp::Subtract).unwrap();
        assert_eq!(s.len(), 1);
        assert!(near(total_area(&s), 75.0), "subtract area={}", total_area(&s));
        assert!(point_in_loops(&s, Vec2::new(2.0, 2.0)));
        assert!(!point_in_loops(&s, Vec2::new(7.0, 7.0)));

        let i = boolean_regions(&a, &b, BoolOp::Intersect).unwrap();
        assert_eq!(i.len(), 1);
        assert!(near(total_area(&i), 25.0), "intersect area={}", total_area(&i));
    }

    #[test]
    fn shared_edge_and_corner_touching_squares() {
        let a = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let adj = vec![rect(10.0, 0.0, 20.0, 10.0)];

        let u = boolean_regions(&a, &adj, BoolOp::Union).unwrap();
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].vertices.len(), 4, "collinear edges should merge: {:?}", u[0].vertices);
        assert!(near(total_area(&u), 200.0));

        assert!(boolean_regions(&a, &adj, BoolOp::Intersect).unwrap().is_empty());
        let s = boolean_regions(&a, &adj, BoolOp::Subtract).unwrap();
        assert!(near(total_area(&s), 100.0));

        // Corner-to-corner pinch at (10, 10).
        let diag = vec![rect(10.0, 10.0, 15.0, 15.0)];
        let uc = boolean_regions(&a, &diag, BoolOp::Union).unwrap();
        assert_eq!(uc.len(), 2);
        assert!(near(total_area(&uc), 125.0));
        assert!(boolean_regions(&a, &diag, BoolOp::Intersect).unwrap().is_empty());
    }

    #[test]
    fn overlapping_and_tangent_circles_preserve_arcs() {
        let r = 5.0_f64;
        let d = 6.0_f64;
        let a = vec![circle_poly(Vec2::ZERO, r)];
        let b = vec![circle_poly(Vec2::new(d, 0.0), r)];
        let lens = 2.0 * r * r * (d / (2.0 * r)).acos() - 0.5 * d * (4.0 * r * r - d * d).sqrt();

        let i = boolean_regions(&a, &b, BoolOp::Intersect).unwrap();
        assert_eq!(i.len(), 1);
        assert!(near(total_area(&i), lens), "lens={lens}, got={}", total_area(&i));
        assert!(i[0].vertices.iter().all(|v| v.bulge.abs() > 1e-3), "arcs must stay arcs");

        let u = boolean_regions(&a, &b, BoolOp::Union).unwrap();
        assert_eq!(u.len(), 1);
        assert!(near(total_area(&u), 2.0 * PI * r * r - lens));

        let s = boolean_regions(&a, &b, BoolOp::Subtract).unwrap();
        assert_eq!(s.len(), 1);
        assert!(near(total_area(&s), PI * r * r - lens));

        // Externally tangent circles at (5, 0).
        let tan_ext = vec![circle_poly(Vec2::new(10.0, 0.0), r)];
        assert!(boolean_regions(&a, &tan_ext, BoolOp::Intersect).unwrap().is_empty());
        let ut = boolean_regions(&a, &tan_ext, BoolOp::Union).unwrap();
        assert_eq!(ut.len(), 2);
        assert!(near(total_area(&ut), 2.0 * PI * r * r));
    }

    #[test]
    fn mixed_rect_circle_split_and_large_coords_and_non_finite() {
        // Subtracting a wide vertical rectangle from a circle splits it into two caps.
        let circ = vec![circle_poly(Vec2::ZERO, 5.0)];
        let strip = vec![rect(-2.0, -10.0, 2.0, 10.0)];
        let caps = boolean_regions(&circ, &strip, BoolOp::Subtract).unwrap();
        assert_eq!(caps.len(), 2, "expected 2 disconnected caps, got {}", caps.len());
        assert!(point_in_loops(&caps, Vec2::new(-3.5, 0.0)));
        assert!(point_in_loops(&caps, Vec2::new(3.5, 0.0)));
        assert!(!point_in_loops(&caps, Vec2::ZERO));

        // Rectangle minus overlapping circle.
        let r = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let c = vec![circle_poly(Vec2::new(10.0, 5.0), 3.0)];
        let cutout = boolean_regions(&r, &c, BoolOp::Subtract).unwrap();
        assert!(near(total_area(&cutout), 100.0 - 0.5 * PI * 9.0));

        // Large survey coordinates (~1e6).
        let off = Vec2::new(1_000_000.0, 2_000_000.0);
        let far_a = vec![rect(off.x, off.y, off.x + 10.0, off.y + 10.0)];
        let far_b = vec![rect(off.x + 4.0, off.y + 4.0, off.x + 14.0, off.y + 14.0)];
        let far_i = boolean_regions(&far_a, &far_b, BoolOp::Intersect).unwrap();
        assert_eq!(far_i.len(), 1);
        assert!(near(total_area(&far_i), 36.0));
        assert!(point_in_loops(&far_i, off + Vec2::new(7.0, 7.0)));

        // Non-finite inputs fail cleanly.
        let bad = vec![Polyline::from_points(&[Vec2::new(f64::NAN, 0.0), Vec2::X, Vec2::Y], true)];
        assert_eq!(boolean_regions(&bad, &r, BoolOp::Union), Err(BoolError::NonFinite));
    }

    #[test]
    fn hard_edge_cases_identical_tangent_disjoint_far_and_limits() {
        let sq = vec![rect(0.0, 0.0, 10.0, 10.0)];
        // Identical inputs: A U A, A & A, A \ A.
        assert!(near(total_area(&boolean_regions(&sq, &sq, BoolOp::Union).unwrap()), 100.0));
        assert!(near(total_area(&boolean_regions(&sq, &sq, BoolOp::Intersect).unwrap()), 100.0));
        assert!(boolean_regions(&sq, &sq, BoolOp::Subtract).unwrap().is_empty());

        // Internally tangent circles: outer r=5 at (0,0), inner r=2 at (3,0) tangent at (5,0)
        // yields a pinched ring (2 loops: outer circle CCW + tangent hole circle CW).
        let outer = vec![circle_poly(Vec2::ZERO, 5.0)];
        let inner = vec![circle_poly(Vec2::new(3.0, 0.0), 2.0)];
        let sub = boolean_regions(&outer, &inner, BoolOp::Subtract).unwrap();
        assert_eq!(sub.len(), 2);
        assert!(near(total_area(&sub), PI * (25.0 - 4.0)));

        // Collinear partial overlap between two squares sharing y=0 from x=0..6 and x=4..10.
        let p1 = vec![rect(0.0, 0.0, 6.0, 4.0)];
        let p2 = vec![rect(4.0, 0.0, 10.0, 6.0)];
        let cu = boolean_regions(&p1, &p2, BoolOp::Union).unwrap();
        assert_eq!(cu.len(), 1);
        assert!(near(total_area(&cu), 24.0 + 36.0 - 8.0));

        // Circle center containment must hold along exact join heights y=0 and y=1e-12.
        assert!(point_in_loops(&outer, Vec2::ZERO));
        assert!(point_in_loops(&outer, Vec2::new(0.0, 1e-12)));

        // Disjoint operand separation (0.5x0.5 at origin + 10x10 at (1e9, 1e9)) preserves both.
        let small = vec![rect(0.0, 0.0, 0.5, 0.5)];
        let far = vec![rect(1e9, 1e9, 1e9 + 10.0, 1e9 + 10.0)];
        let du = boolean_regions(&small, &far, BoolOp::Union).unwrap();
        assert_eq!(du.len(), 2);
        assert!(near(total_area(&du), 100.25));
        let ds = boolean_regions(&small, &far, BoolOp::Subtract).unwrap();
        assert_eq!(ds.len(), 1);
        assert!(near(total_area(&ds), 0.25));

        // `[small, far]` united with an overlapping third square near the origin preserves `far`.
        let small_ov = vec![rect(0.25, 0.0, 0.75, 0.5)];
        let mut both = small.clone();
        both.extend(far);
        let mu = boolean_regions(&both, &small_ov, BoolOp::Union).unwrap();
        assert_eq!(mu.len(), 2);
        assert!(near(total_area(&mu), 100.375));

        // Extreme nested ratio inside the same overlapping cluster rejects cleanly instead of erasing.
        let huge = vec![rect(-1e9, -1e9, 1e9, 1e9)];
        let tiny_inside = vec![rect(0.0, 0.0, 1e-5, 1e-5)];
        assert_eq!(boolean_regions(&huge, &tiny_inside, BoolOp::Subtract), Err(BoolError::TooComplex));

        // Enforces MAX_INPUT_SEGMENTS and MAX_OUTPUT_LOOPS on identity path.
        let many_segs = Polyline::from_points(&(0..=MAX_INPUT_SEGMENTS).map(|i| Vec2::new(i as f64, 0.0)).collect::<Vec<_>>(), true);
        assert_eq!(boolean_regions(&[many_segs], &sq, BoolOp::Union), Err(BoolError::TooComplex));
        let many_loops: Vec<Polyline> = (0..=MAX_OUTPUT_LOOPS).map(|i| rect(i as f64 * 2.0, 0.0, i as f64 * 2.0 + 1.0, 1.0)).collect();
        assert_eq!(boolean_regions(&[], &many_loops, BoolOp::Union), Err(BoolError::TooComplex));

        // Large overlapping N-gons (1000 vertices each) complete accurately via spatial sweep.
        let ngon = |off: Vec2| -> Polyline {
            let pts: Vec<Vec2> = (0..1000)
                .map(|k| {
                    let ang = 2.0 * PI * (k as f64) / 1000.0;
                    off + Vec2::new(ang.cos() * 10.0, ang.sin() * 10.0)
                })
                .collect();
            Polyline::from_points(&pts, true)
        };
        let na = vec![ngon(Vec2::ZERO)];
        let nb = vec![ngon(Vec2::new(10.0, 0.0))];
        let ni = boolean_regions(&na, &nb, BoolOp::Intersect).unwrap();
        assert_eq!(ni.len(), 1);
        let r = 10.0_f64;
        let d = 10.0_f64;
        let expected_lens = 2.0 * r * r * (d / (2.0 * r)).acos() - 0.5 * d * (4.0 * r * r - d * d).sqrt();
        assert!((total_area(&ni) - expected_lens).abs() < 0.05);

        // Shallow circular cap intersected with covering square preserves the nonzero cap face
        // (arc + chord share endpoints with sagitta ~ 1e-5; must not be deduplicated away).
        let bulge = 1e-5_f64;
        let cap_loop = vec![Polyline {
            vertices: vec![PolyVertex::with_bulge(Vec2::new(-1.0, 0.0), bulge), PolyVertex::new(Vec2::new(1.0, 0.0))],
            closed: true,
        }];
        let cover = vec![rect(-2.0, -1.0, 2.0, 1.0)];
        let cap_int = boolean_regions(&cap_loop, &cover, BoolOp::Intersect).unwrap();
        assert_eq!(cap_int.len(), 1, "shallow cap dropped by edge dedup");
        let expected_cap_area = cap_loop[0].area();
        assert!((total_area(&cap_int) - expected_cap_area).abs() <= 1e-10 * expected_cap_area, "cap area mismatch");

        // Shallow-arc point-in-loop containment matches analytical interior near y=0.
        assert!(point_in_loops(&cap_loop, Vec2::new(0.0, -5e-6)));
        assert!(!point_in_loops(&cap_loop, Vec2::new(0.0, -2e-5)));
    }
}
