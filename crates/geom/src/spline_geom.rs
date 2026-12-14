//! Exact closest-point and intersection solvers for NURBS [`Spline`] curves (subdivision +
//! safeguarded Newton-Raphson / Brent refinement with scale-relative tolerances).

use crate::{Arc, Bounds2, Circle, Line, Segment, Spline, Vec2};

const MAX_CLOSEST_SAMPLES: usize = 2048;
const MAX_SUBDIV_NODES: usize = 4096;
const MAX_INTERSECTIONS: usize = 256;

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
        && sp.weights.iter().all(|w| w.is_finite())
}

fn spline_scale(sp: &Spline) -> f64 {
    let bb = Bounds2::from_points(sp.control.iter().copied());
    bb.min.dist(bb.max).max(1.0)
}

fn span_samples(sp: &Spline, per_span: usize, max_total: usize) -> Vec<f64> {
    let (lo, hi) = sp.domain();
    let spans: Vec<(f64, f64)> = sp.knot_spans().take(max_total).collect();
    if spans.is_empty() {
        return vec![lo, hi];
    }
    let steps = (max_total / spans.len()).clamp(1, per_span);
    let steps_f = f64::from(u32::try_from(steps).unwrap_or(1));
    let mut out = Vec::with_capacity(spans.len().saturating_mul(steps).saturating_add(1));
    for (a, b) in spans {
        for i in 0..steps {
            let i_f = f64::from(u32::try_from(i).unwrap_or(0));
            out.push(a + (b - a) * (i_f / steps_f));
        }
    }
    out.push(hi);
    out
}

fn second_derivative(sp: &Spline, t: f64, lo: f64, hi: f64) -> Vec2 {
    let h = ((hi - lo) * 1e-6).max(1e-12);
    let ta = (t - h).max(lo);
    let tb = (t + h).min(hi);
    let dt = tb - ta;
    if dt <= 1e-15 {
        return Vec2::ZERO;
    }
    let d2 = (sp.derivative(tb) - sp.derivative(ta)) / dt;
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
        let d1 = sp.derivative(u);
        (pt - p).dot(d1)
    };
    let dg_fn = |u: f64| {
        let pt = sp.eval_valid(u, lo, hi);
        let d1 = sp.derivative(u);
        let d2 = second_derivative(sp, u, lo, hi);
        d1.len2() + (pt - p).dot(d2)
    };
    let g_tol = 1e-13 * scale * scale;
    let ga = g_fn(b_lo);
    let gb = g_fn(b_hi);
    if ga.is_finite()
        && gb.is_finite()
        && ga <= 0.0
        && gb >= 0.0
        && let Some(root_t) = newton_bisect(b_lo, ga, b_hi, gb, g_tol, &g_fn, &dg_fn)
    {
        let pt = sp.eval_valid(root_t, lo, hi);
        return (root_t, pt, (pt - p).len2());
    }

    let mut best_pt = sp.eval_valid(t, lo, hi);
    let mut best_d2 = (best_pt - p).len2();
    let domain_tol = 1e-13 * (hi - lo);

    for _ in 0..24 {
        let d1 = sp.derivative(t);
        let d2 = second_derivative(sp, t, lo, hi);
        let diff = best_pt - p;
        let g = diff.dot(d1);
        if g.abs() <= 1e-12 * scale * d1.len().max(1e-12) {
            break;
        }
        let dg = d1.len2() + diff.dot(d2);
        if dg <= 1e-24 * scale * scale {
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

fn newton_bisect(mut a: f64, mut fa: f64, mut b: f64, mut fb: f64, tol: f64, f: &impl Fn(f64) -> f64, df: &impl Fn(f64) -> f64) -> Option<f64> {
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
    for _ in 0..48 {
        let ft = f(t);
        if !ft.is_finite() {
            return None;
        }
        if ft.abs() <= tol || (b - a) <= 1e-14 * a.abs().max(b.abs()).max(1.0) {
            return Some(t);
        }
        if fa * ft <= 0.0 {
            b = t;
            fb = ft;
        } else {
            a = t;
            fa = ft;
        }
        let d = df(t);
        let next = if d.is_finite() && d.abs() > 1e-18 { t - ft / d } else { 0.5 * (a + b) };
        t = if next > a && next < b { next } else { 0.5 * (a + b) };
    }
    let _ = fb;
    Some(t)
}

fn find_roots_scalar(sp: &Spline, scale: f64, f: &impl Fn(f64) -> f64, df: &impl Fn(f64) -> f64) -> Vec<(f64, Vec2)> {
    let (lo, hi) = sp.domain();
    let span_w = (hi - lo).max(1e-12);
    let root_tol = (scale * 1e-13).max(1e-14);
    let tan_tol = (scale * 1e-8).max(1e-9);
    let ts = span_samples(sp, 8, MAX_CLOSEST_SAMPLES);
    let fs: Vec<f64> = ts.iter().map(|&t| f(t)).collect();
    let mut roots: Vec<f64> = Vec::new();

    for i in 0..ts.len().saturating_sub(1) {
        let (Some(&t0), Some(&t1)) = (ts.get(i), ts.get(i + 1)) else { continue };
        let (Some(&f0), Some(&f1)) = (fs.get(i), fs.get(i + 1)) else { continue };
        if !f0.is_finite() || !f1.is_finite() {
            continue;
        }
        if f0.abs() <= root_tol {
            roots.push(t0);
        } else if (f0 * f1 < 0.0 || f1.abs() <= root_tol)
            && let Some(r) = newton_bisect(t0, f0, t1, f1, root_tol, f, df)
        {
            roots.push(r);
        }
    }

    for i in 1..ts.len().saturating_sub(1) {
        let (Some(&fa), Some(&fm), Some(&fb)) = (fs.get(i - 1), fs.get(i), fs.get(i + 1)) else { continue };
        let same_sign = (fa > 0.0 && fm > 0.0 && fb > 0.0) || (fa < 0.0 && fm < 0.0 && fb < 0.0);
        if same_sign && fm.abs() <= 0.05 * scale && fm.abs() <= fa.abs() && fm.abs() <= fb.abs() {
            let (Some(&ta), Some(&tb)) = (ts.get(i - 1), ts.get(i + 1)) else { continue };
            let (tmin, _) = golden_min_scalar(ta, tb, &|t| f(t).abs(), 48);
            if f(tmin).abs() <= tan_tol {
                roots.push(tmin);
            }
        }
    }

    roots.sort_by(f64::total_cmp);
    let param_eps = 1e-8 * span_w;
    roots.dedup_by(|a, b| (*a - *b).abs() <= param_eps);
    roots.truncate(MAX_INTERSECTIONS);
    roots.into_iter().map(|t| (t, sp.eval_valid(t, lo, hi))).collect()
}

fn box_for_interval(sp: &Spline, lo: f64, hi: f64, u0: f64, u1: f64, tol: f64) -> Bounds2 {
    let mut b = Bounds2::EMPTY;
    let pts = [0.0, 0.25, 0.5, 0.75, 1.0].map(|k| sp.eval_valid(u0 + (u1 - u0) * k, lo, hi));
    for p in pts {
        b.add(p);
    }
    let chord = pts[0].dist(pts[4]);
    let mid_sag = pts[2].dist(pts[0].mid(pts[4]));
    let q_sag = pts[1].dist(pts[0].mid(pts[2])).max(pts[3].dist(pts[2].mid(pts[4])));
    let pad = (mid_sag.max(q_sag) * 2.0 + chord * 0.05).max(tol * 8.0);
    b.expand(pad)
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
    let tight_tol = (scale * 1e-12).max(1e-13);

    for _ in 0..20 {
        if res2 <= tight_tol * tight_tol {
            return Some((u, v, p1.mid(p2)));
        }
        let d1 = s1.derivative(u);
        let d2 = s2.derivative(v);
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
        // Fallback for tangent / nearly singular crossings: alternating 1D closest-point refinement.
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
    /// Exact `(parameter, point)` on the spline closest to `p` (span-aware sampling + safeguarded
    /// Newton-Raphson + golden-section polish). Returns `None` if the spline or `p` is invalid.
    pub fn closest_param(&self, p: Vec2) -> Option<(f64, Vec2)> {
        if !is_finite_spline(self) || !p.is_finite() {
            return None;
        }
        let (lo, hi) = self.domain();
        let scale = spline_scale(self);
        let ts = span_samples(self, 8, MAX_CLOSEST_SAMPLES);
        let ds: Vec<f64> = ts.iter().map(|&t| (self.eval_valid(t, lo, hi) - p).len2()).collect();

        let mut cands: Vec<(f64, f64, f64, f64)> = Vec::new();
        for i in 0..ts.len() {
            let Some(&t) = ts.get(i) else { continue };
            let Some(&d) = ds.get(i) else { continue };
            let prev_d = i.checked_sub(1).and_then(|j| ds.get(j)).copied().unwrap_or(f64::INFINITY);
            let next_d = ds.get(i + 1).copied().unwrap_or(f64::INFINITY);
            if d <= prev_d && d <= next_d {
                let b_lo = i.checked_sub(1).and_then(|j| ts.get(j)).copied().unwrap_or(lo);
                let b_hi = ts.get(i + 1).copied().unwrap_or(hi);
                cands.push((d, t, b_lo, b_hi));
            }
        }
        cands.sort_by(|a, b| a.0.total_cmp(&b.0));
        cands.truncate(16);

        let mut best: Option<(f64, Vec2, f64)> = None;
        for &(_, t, b_lo, b_hi) in &cands {
            let cand = refine_closest_candidate(self, p, (lo, hi), scale, (b_lo, b_hi), t);
            if best.is_none_or(|(_, _, bd2)| cand.2 < bd2) {
                best = Some(cand);
            }
        }
        for ep in [lo, hi] {
            let pt = self.eval_valid(ep, lo, hi);
            let d2 = (pt - p).len2();
            if best.is_none_or(|(_, _, bd2)| d2 < bd2) {
                best = Some((ep, pt, d2));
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
        if !is_finite_spline(self) || !line.a.is_finite() || !line.b.is_finite() {
            return Vec::new();
        }
        let len = line.len();
        if len <= 1e-15 {
            return Vec::new();
        }
        let (lo, hi) = self.domain();
        let scale = spline_scale(self);
        let dir = (line.b - line.a) / len;
        let f = |t: f64| (self.eval_valid(t, lo, hi) - line.a).cross(dir);
        let df = |t: f64| self.derivative(t).cross(dir);
        let mut hits = find_roots_scalar(self, scale, &f, &df);
        if !infinite {
            let tol = (scale * 1e-8).max(1e-9);
            let pad = (tol / len).min(0.25);
            hits.retain(|(_, pt)| {
                let u = line.param_of(*pt);
                (-pad..=1.0 + pad).contains(&u) && pt.dist(line.closest(*pt)) <= tol
            });
        }
        hits
    }

    /// Exact intersections between the spline and a full `circle`.
    pub fn intersect_circle(&self, circle: &Circle) -> Vec<(f64, Vec2)> {
        if !is_finite_spline(self) || !circle.center.is_finite() || !circle.radius.is_finite() || circle.radius <= 1e-15 {
            return Vec::new();
        }
        let (lo, hi) = self.domain();
        let scale = spline_scale(self).max(circle.radius);
        let r = circle.radius;
        let r2 = r * r;
        let f = |t: f64| ((self.eval_valid(t, lo, hi) - circle.center).len2() - r2) / (2.0 * r);
        let df = |t: f64| (self.eval_valid(t, lo, hi) - circle.center).dot(self.derivative(t)) / r;
        find_roots_scalar(self, scale, &f, &df)
    }

    /// Exact intersections between the spline and a circular `arc`.
    pub fn intersect_arc(&self, arc: &Arc) -> Vec<(f64, Vec2)> {
        let mut hits = self.intersect_circle(&Circle::new(arc.center, arc.radius));
        hits.retain(|(_, pt)| arc.contains_angle(arc.center.angle_to(*pt)));
        hits
    }

    /// Exact intersections between the spline and a line/arc [`Segment`].
    pub fn intersect_segment(&self, seg: &Segment) -> Vec<(f64, Vec2)> {
        match seg {
            Segment::Line(l) => self.intersect_line(l, false),
            Segment::Arc { arc, .. } => self.intersect_arc(arc),
        }
    }

    /// Exact intersections `(t_self, t_other, point)` between two valid splines.
    pub fn intersect_spline(&self, other: &Spline) -> Vec<(f64, f64, Vec2)> {
        if !is_finite_spline(self) || !is_finite_spline(other) {
            return Vec::new();
        }
        let (lo1, hi1) = self.domain();
        let (lo2, hi2) = other.domain();
        let scale = spline_scale(self).max(spline_scale(other));
        let tol = (scale * 1e-8).max(1e-9);

        let ts1 = span_samples(self, 3, 192);
        let ts2 = span_samples(other, 3, 192);
        let iv1: Vec<(f64, f64, Bounds2)> = ts1
            .windows(2)
            .filter_map(|w| Some((w.first().copied()?, w.get(1).copied()?)))
            .map(|(a, b)| (a, b, box_for_interval(self, lo1, hi1, a, b, tol)))
            .collect();
        let iv2: Vec<(f64, f64, Bounds2)> = ts2
            .windows(2)
            .filter_map(|w| Some((w.first().copied()?, w.get(1).copied()?)))
            .map(|(a, b)| (a, b, box_for_interval(other, lo2, hi2, a, b, tol)))
            .collect();

        let mut stack: Vec<(f64, f64, Bounds2, f64, f64, Bounds2, usize)> = Vec::new();
        for &(u0, u1, b1) in &iv1 {
            for &(v0, v1, b2) in &iv2 {
                if b1.intersects(&b2) && stack.len() < MAX_SUBDIV_NODES {
                    stack.push((u0, u1, b1, v0, v1, b2, 0));
                }
            }
        }

        let mut hits: Vec<(f64, f64, Vec2)> = Vec::new();
        let mut popped = 0usize;
        while let Some((u0, u1, b1, v0, v1, b2, depth)) = stack.pop() {
            popped += 1;
            if popped > MAX_SUBDIV_NODES || hits.len() >= MAX_INTERSECTIONS {
                break;
            }
            let d1 = b1.min.dist(b1.max);
            let d2 = b2.min.dist(b2.max);
            if d1.max(d2) <= scale * 0.05 || depth >= 10 {
                if let Some(hit) = solve_spline_pair_leaf(self, other, (u0, u1), (v0, v1), scale, tol) {
                    hits.push(hit);
                }
                continue;
            }
            if d1 >= d2 {
                let um = 0.5 * (u0 + u1);
                for (ua, ub) in [(um, u1), (u0, um)] {
                    let nb = box_for_interval(self, lo1, hi1, ua, ub, tol);
                    if nb.intersects(&b2) && stack.len() < MAX_SUBDIV_NODES {
                        stack.push((ua, ub, nb, v0, v1, b2, depth + 1));
                    }
                }
            } else {
                let vm = 0.5 * (v0 + v1);
                for (va, vb) in [(vm, v1), (v0, vm)] {
                    let nb = box_for_interval(other, lo2, hi2, va, vb, tol);
                    if b1.intersects(&nb) && stack.len() < MAX_SUBDIV_NODES {
                        stack.push((u0, u1, b1, va, vb, nb, depth + 1));
                    }
                }
            }
        }

        hits.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let eps_u = 1e-6 * (hi1 - lo1);
        let eps_v = 1e-6 * (hi2 - lo2);
        let mut dedup: Vec<(f64, f64, Vec2)> = Vec::with_capacity(hits.len());
        for hit in hits {
            let duplicate = dedup.iter().any(|h| ((h.0 - hit.0).abs() <= eps_u && (h.1 - hit.1).abs() <= eps_v) || h.2.dist(hit.2) <= tol * 10.0);
            if !duplicate {
                dedup.push(hit);
            }
        }
        dedup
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
    fn closest_param_is_orthogonal_on_cubic_conic_closed_and_far_coords() {
        let sp = sample_cubic();
        let target = Vec2::new(4.2, 2.8);
        let (t, pt) = sp.closest_param(target).unwrap();
        let d1 = sp.derivative(t);
        let orth = (pt - target).dot(d1).abs() / (pt.dist(target) * d1.len());
        assert!(orth < 1e-11, "not orthogonal: {orth}");

        // Rational conic arc from (5,0) to (0,5): exact radius 5 around origin.
        let quarter = Spline::from_conic_arc(Vec2::ZERO, Vec2::X * 5.0, Vec2::Y * 5.0, 0.0, PI / 2.0).unwrap();
        let q = Vec2::new(6.0, 6.0);
        let cp = quarter.closest(q).unwrap();
        assert!(cp.near(Vec2::new(5.0 / 2.0_f64.sqrt(), 5.0 / 2.0_f64.sqrt()), 1e-11), "{cp:?}");

        // Closed spline closest point and survey coordinates (1e6, 2e6).
        let off = Vec2::new(1_000_000.0, 2_000_000.0);
        let shifted = Spline { control: sp.control.iter().map(|c| *c + off).collect(), ..sp.clone() };
        let (ts, pts) = shifted.closest_param(target + off).unwrap();
        assert!((ts - t).abs() < 1e-9);
        assert!(pts.near(pt + off, 1e-9));

        // Closed loop through 4 fit points: closest point from (0, 5) must be at least as close
        // as fit point (0, 2) and satisfy exact orthogonality.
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

        // Bounded vs infinite line.
        let short = Line::new(Vec2::new(-1.0, 1.0), Vec2::new(1.0, 1.0));
        assert_eq!(sp.intersect_line(&short, false).len(), 1);
        assert_eq!(sp.intersect_line(&short, true).len(), 3);

        // Arch through (0,0), (2,2), (4,0): horizontal tangent at apex (2, 2).
        let arch = Spline::from_fit_points(&[Vec2::new(0.0, 0.0), Vec2::new(2.0, 2.0), Vec2::new(4.0, 0.0)]);
        let (lo, hi) = arch.domain();
        let apex = arch.eval(0.5 * (lo + hi));
        let tan_line = Line::new(Vec2::new(-1.0, apex.y), Vec2::new(5.0, apex.y));
        let thits = arch.intersect_line(&tan_line, false);
        assert_eq!(thits.len(), 1, "{thits:?}");
        assert!(thits[0].1.near(apex, 1e-8), "{thits:?}");

        // Circle and bounded arc intersections.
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

        // Rational quarter circle vs straight cubic spline crossing twice along chord/diagonal.
        let q = Spline::from_conic_arc(Vec2::ZERO, Vec2::X * 5.0, Vec2::Y * 5.0, 0.0, PI / 2.0).unwrap();
        let diag = Spline::from_control(vec![Vec2::ZERO, Vec2::new(2.0, 2.0), Vec2::new(4.0, 4.0), Vec2::new(6.0, 6.0)], 3);
        let qhits = q.intersect_spline(&diag);
        assert_eq!(qhits.len(), 1, "{qhits:?}");
        assert!(qhits[0].2.near(Vec2::new(5.0 / 2.0_f64.sqrt(), 5.0 / 2.0_f64.sqrt()), 1e-9));

        // Disjoint and NaN splines stay empty and never panic.
        let far = Spline::from_fit_points(&[Vec2::new(100.0, 100.0), Vec2::new(110.0, 105.0), Vec2::new(120.0, 100.0)]);
        assert!(s1.intersect_spline(&far).is_empty());
        let bad = Spline::from_control(vec![Vec2::new(f64::NAN, 0.0), Vec2::X, Vec2::Y, Vec2::ZERO], 3);
        assert!(bad.closest(Vec2::ZERO).is_none());
        assert!(s1.intersect_spline(&bad).is_empty());
    }
}
