//! NURBS operations for the editing commands (TRIM, EXTEND, JOIN, LENGTHEN, FILLET): first
//! derivatives, knot insertion (Boehm), splitting, clamping, Bézier decomposition, degree
//! elevation, end-to-end joining, rational splines for lines and circular/elliptical arcs,
//! straight end extensions and arc length; plus arc length along an ellipse.
//!
//! Textbook algorithms written from the mathematics. Every loop is capped and degenerate input
//! gives `None` (or a zero vector), never a panic or NaN.

use std::f64::consts::FRAC_PI_2;

use crate::spline::{MAX_STACK_DEGREE, basis, find_span};
use crate::{EPS, Ellipse, Spline, TAU, Vec2};

/// Highest degree the editing operations work with.
pub const MAX_EDIT_DEGREE: usize = 25;
/// Most control points a single knot insertion grows a spline to.
const MAX_EDIT_CONTROL: usize = 50_000;
/// Most knot insertions one split makes (the degree of any spline drawn in practice).
const MAX_SPLIT_INSERTS: usize = 64;
/// Most control points a Bézier decomposition (and so a degree elevation or join) produces.
const MAX_DECOMPOSED: usize = 10_000;

/// A homogeneous control point: (w·P, w).
type H = (Vec2, f64);

fn hlerp(a: H, b: H, t: f64) -> H {
    (a.0 * (1.0 - t) + b.0 * t, a.1 * (1.0 - t) + b.1 * t)
}

fn hpoint(h: H) -> Vec2 {
    if h.1.abs() > 1e-300 { h.0 / h.1 } else { h.0 }
}

fn poly_len(pts: &[Vec2]) -> f64 {
    pts.windows(2).filter_map(|w| Some(w.first()?.dist(*w.get(1)?))).sum()
}

/// A smaller denominator is treated as zero by the spline derivative.
const MIN_WEIGHT_SUM: f64 = 1e-300;
const MIN_LENGTH_SPAN: f64 = 1e-15;
const OUTER_NODE: f64 = 0.906_179_845_938_664;

/// Five-point Gauss–Legendre nodes and weights on [-1, 1].
const GAUSS: [(f64, f64); 5] = [
    (0.0, 0.568_888_888_888_888_9),
    (-0.538_469_310_105_683_1, 0.478_628_670_499_366_5),
    (0.538_469_310_105_683_1, 0.478_628_670_499_366_5),
    (-OUTER_NODE, 0.236_926_885_056_189_1),
    (OUTER_NODE, 0.236_926_885_056_189_1),
];

#[expect(clippy::many_single_char_names, reason = "Gauss–Legendre quadrature uses conventional a/b/f/m/h/x/w notation.")]
fn gauss(a: f64, b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let (m, h) = (f64::midpoint(a, b), (b - a) / 2.0);
    GAUSS.iter().map(|(x, w)| w * f(m + h * x)).sum::<f64>() * h
}

/// Most halvings `adaptive_gauss` makes of one panel: with `param_at_length`'s 60 bisections
/// this bounds the work a hostile spline can ask for.
const MAX_GAUSS_DEPTH: usize = 10;

/// `gauss` over [a, b], halving until the two halves agree with the whole: a fixed panel count
/// is far off on a tight bend, and the arc-length inverse must agree with the measure. `floor`
/// is the smallest size the agreement is measured against, for an integrand that may sum to
/// about zero (a signed area); 0 for one that can't (a length).
fn adaptive_gauss(a: f64, b: f64, whole: f64, f: &impl Fn(f64) -> f64, depth: usize, floor: f64) -> f64 {
    gauss_estimate(a, b, whole, f, depth, floor).value
}

/// Editing operations keep the best estimate at the depth limit. A measurement
/// should also know whether every panel met the requested tolerance.
struct Integral {
    value: f64,
    converged: bool,
}

/// If even the outermost nodes are strictly inside the panel, the five
/// samples are distinct. A large offset can otherwise round them to the ends.
fn resolved_panel(a: f64, b: f64) -> bool {
    let mid = f64::midpoint(a, b);
    let offset = (b - a) * 0.5 * OUTER_NODE;
    a < mid - offset && mid + offset < b
}

// Check the actual rounded gaps of the ten samples on the two halves,
// including the ends, even on Bézier subpieces.
fn samples_cover(a: f64, b: f64, reach: f64) -> bool {
    if b - a <= reach {
        return true;
    }
    let covered = |lo, hi| {
        let mid = f64::midpoint(lo, hi);
        let half = (hi - lo) * 0.5;
        let [center, inner_left, inner_right, left, right] = GAUSS.map(|(node, _)| mid + half * node);
        let nodes = [left, inner_left, center, inner_right, right];
        (left - lo).max(hi - right) <= reach && nodes.windows(2).all(|pair| pair[1] - pair[0] <= 2.0 * reach)
    };
    let mid = f64::midpoint(a, b);
    covered(a, mid) && covered(mid, b)
}

#[expect(
    clippy::many_single_char_names,
    reason = "Adaptive quadrature keeps the panel endpoints, midpoint and left/right integrals in mathematical notation."
)]
fn gauss_estimate(a: f64, b: f64, whole: f64, f: &impl Fn(f64) -> f64, depth: usize, floor: f64) -> Integral {
    let m = f64::midpoint(a, b);
    let (l, r) = (gauss(a, m, f), gauss(m, b, f));
    let value = l + r;
    let accurate = (value - whole).abs() <= 1e-10 * value.abs().max(floor);
    if depth == 0 || !value.is_finite() || accurate {
        return Integral { value, converged: accurate && value.is_finite() && resolved_panel(a, m) && resolved_panel(m, b) };
    }
    let left = gauss_estimate(a, m, l, f, depth - 1, floor);
    let right = gauss_estimate(m, b, r, f, depth - 1, floor);
    Integral { value: left.value + right.value, converged: left.converged && right.converged }
}

/// Clamped knots over Bézier pieces meeting at `breaks`, for degree `p`.
fn bezier_knots(breaks: &[f64], p: usize) -> Vec<f64> {
    let mut k = Vec::with_capacity(breaks.len() * p + 2);
    let n = breaks.len();
    for (i, b) in breaks.iter().enumerate() {
        let m = if i == 0 || i + 1 == n { p + 1 } else { p };
        k.extend(std::iter::repeat_n(*b, m));
    }
    k
}

/// One degree elevation of a homogeneous Bézier piece.
#[expect(clippy::cast_precision_loss, reason = "Bézier pieces are bounded by MAX_EDIT_DEGREE, so their control indices are exact as f64.")]
fn elevate_bezier(p: &[H]) -> Vec<H> {
    let n = p.len();
    let zero = (Vec2::ZERO, 0.0);
    (0..=n)
        .map(|i| {
            let prev = i.checked_sub(1).and_then(|j| p.get(j)).copied().unwrap_or(zero);
            let cur = p.get(i).copied().unwrap_or(zero);
            hlerp(cur, prev, i as f64 / n as f64)
        })
        .collect()
}

/// A closed spline's fit points in the other direction, still from the seam: the first point
/// (with its repeats, a kink) stays first and the rest turn round, as AutoCAD 2024's REVERSE
/// leaves them; a repeated closing point stays last.
fn reversed_loop(fit: &[Vec2]) -> Vec<Vec2> {
    let Some(seam) = fit.first().copied() else { return Vec::new() };
    let at_seam = |q: &&Vec2| q.near(seam, 1e-12);
    let lead = fit.iter().take_while(at_seam).count();
    let trail = fit.iter().skip(lead).rev().take_while(at_seam).count();
    let middle = fit.get(lead..fit.len() - trail).unwrap_or(&[]);
    let mut out = fit.get(..lead).unwrap_or(&[]).to_vec();
    out.extend(middle.iter().rev());
    out.extend(fit.get(fit.len() - trail..).unwrap_or(&[]));
    out
}

/// Basis functions of degree `p` in `n[..=p]` and of degree `p - 1` in `lower[..p]` for `p >= 1`,
/// in one Cox-de Boor sweep: the degree `p - 1` values are the state just before the last step,
/// so they match [`basis`] exactly. `left` and `right` are scratch of `p + 1` values; the outputs
/// stay untouched when a slice is too short.
#[allow(clippy::too_many_arguments)]
fn basis_pair_into(span: usize, u: f64, p: usize, knots: &[f64], n: &mut [f64], lower: &mut [f64], left: &mut [f64], right: &mut [f64]) {
    if p == 0 || n.len() <= p || lower.len() < p || left.len() <= p || right.len() <= p {
        return;
    }
    n[0] = 1.0;
    for j in 1..=p {
        let k = |i: isize| knots.get(i.max(0) as usize).copied().unwrap_or(0.0);
        left[j] = u - k(span as isize + 1 - j as isize);
        right[j] = k(span as isize + j as isize) - u;
        if j == p {
            lower[..p].copy_from_slice(&n[..p]);
        }
        let mut saved = 0.0;
        for r in 0..j {
            let den = right[r + 1] + left[j - r];
            let tmp = if den.abs() > 1e-300 { n[r] / den } else { 0.0 };
            n[r] = saved + right[r + 1] * tmp;
            saved = left[j - r] * tmp;
        }
        n[j] = saved;
    }
}

impl Spline {
    fn weight(&self, i: usize) -> f64 {
        if self.weights.is_empty() { 1.0 } else { self.weights.get(i).copied().unwrap_or(1.0) }
    }

    /// True when the spline carries weights (a NURBS rather than a plain B-spline).
    pub fn is_rational(&self) -> bool {
        !self.weights.is_empty()
    }

    fn homogeneous(&self) -> Vec<H> {
        self.control
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let w = self.weight(i);
                (*c * w, w)
            })
            .collect()
    }

    fn from_homogeneous(degree: usize, knots: Vec<f64>, h: &[H], rational: bool) -> Spline {
        Spline {
            degree,
            knots,
            control: h.iter().map(|x| hpoint(*x)).collect(),
            weights: if rational { h.iter().map(|x| x.1).collect() } else { Vec::new() },
            ..Spline::default()
        }
    }

    /// First derivative dC/dt (zero on an invalid spline).
    pub fn derivative(&self, t: f64) -> Vec2 {
        if !self.is_valid() {
            return Vec2::ZERO;
        }
        self.derivative_unchecked(t)
    }

    /// First derivative without re-validating the spline. The caller must have confirmed
    /// [`Spline::is_valid`] already; integration calls this once per sample, and re-running the
    /// O(knots) validity scan each time would make measuring a valid spline quadratic (CWE-407).
    /// Up to degree [`MAX_STACK_DEGREE`] both bases come from one stack-only sweep; higher degrees
    /// compute them on the heap.
    pub(crate) fn derivative_unchecked(&self, t: f64) -> Vec2 {
        let d = self.velocity(t);
        if d.is_finite() { d } else { Vec2::ZERO }
    }

    /// [`Spline::derivative_unchecked`] before a value past f64's range is read as zero.
    #[expect(
        clippy::cast_precision_loss,
        clippy::many_single_char_names,
        reason = "The NURBS derivative keeps its standard equation notation, and MAX_DEGREE makes p exact as f64."
    )]
    fn velocity(&self, t: f64) -> Vec2 {
        let p = self.degree;
        let Some(n) = self.control.len().checked_sub(1) else { return Vec2::ZERO };
        let (lo, hi) = self.domain();
        let t = if t.is_finite() { t.clamp(lo, hi) } else { lo };
        let span = find_span(n, p, t, &self.knots);
        let (mut sb, mut sd, mut sl, mut sr) =
            ([0.0; MAX_STACK_DEGREE + 1], [0.0; MAX_STACK_DEGREE + 1], [0.0; MAX_STACK_DEGREE + 1], [0.0; MAX_STACK_DEGREE + 1]);
        let (hb, hd);
        let (nb, nd): (&[f64], &[f64]) = if (1..=MAX_STACK_DEGREE).contains(&p) {
            basis_pair_into(span, t, p, &self.knots, &mut sb, &mut sd, &mut sl, &mut sr);
            (&sb, &sd)
        } else {
            hb = basis(span, t, p, &self.knots);
            hd = basis(span, t, p - 1, &self.knots);
            (&hb, &hd)
        };
        let k = |i: usize| self.knots.get(i).copied().unwrap_or(0.0);
        let ratio = |num: Option<&f64>, den: f64| if den.abs() > 1e-300 { num.copied().unwrap_or(0.0) / den } else { 0.0 };
        let (mut a, mut w, mut da, mut dw) = (Vec2::ZERO, 0.0, Vec2::ZERO, 0.0);
        for j in 0..=p {
            let Some(i) = (span + j).checked_sub(p) else { continue };
            let Some(c) = self.control.get(i) else { continue };
            let wi = self.weight(i);
            let n0 = nb.get(j).copied().unwrap_or(0.0);
            // N'_{i,p} = p (N_{i,p-1} / (u_{i+p} - u_i) - N_{i+1,p-1} / (u_{i+p+1} - u_{i+1})).
            let left = if j >= 1 { ratio(nd.get(j - 1), k(i + p) - k(i)) } else { 0.0 };
            let right = if j < p { ratio(nd.get(j), k(i + p + 1) - k(i + 1)) } else { 0.0 };
            let dn = p as f64 * (left - right);
            a += *c * (n0 * wi);
            w += n0 * wi;
            da += *c * (dn * wi);
            dw += dn * wi;
        }
        if w.abs() < MIN_WEIGHT_SUM {
            return Vec2::ZERO;
        }
        (da - a / w * dw) / w
    }

    /// Unit tangent at `t` in the direction of increasing parameter; a central difference stands
    /// in where the derivative vanishes. Zero when the curve does not move at all.
    pub fn unit_tangent(&self, t: f64) -> Vec2 {
        let d = self.derivative(t).normalized();
        if d != Vec2::ZERO {
            return d;
        }
        let (lo, hi) = self.domain();
        let h = (hi - lo) * 1e-6;
        (self.eval((t + h).min(hi)) - self.eval((t - h).max(lo))).normalized()
    }

    /// Insert knot `t` once (Boehm's algorithm, in homogeneous coordinates). The result has no
    /// fit data and is open.
    #[expect(clippy::many_single_char_names, reason = "Boehm knot insertion keeps the standard p/n/k/i/h/a equation notation.")]
    pub fn insert_knot(&self, t: f64) -> Option<Spline> {
        if !self.is_valid() || !t.is_finite() || self.control.len() >= MAX_EDIT_CONTROL {
            return None;
        }
        let p = self.degree;
        let n = self.control.len();
        let (lo, hi) = self.domain();
        let t = t.clamp(lo, hi);
        // Span k: the last knot index in p..n with knots[k] <= t.
        let mut k = p;
        for i in p..n {
            if *self.knots.get(i)? <= t {
                k = i;
            }
        }
        let h = self.homogeneous();
        let mut out = Vec::with_capacity(n + 1);
        for i in 0..=n {
            let pt = if i + p <= k {
                *h.get(i)?
            } else if i > k {
                *h.get(i - 1)?
            } else {
                let ki = *self.knots.get(i)?;
                let kip = *self.knots.get(i + p)?;
                let a = if (kip - ki).abs() < 1e-300 { 0.0 } else { (t - ki) / (kip - ki) };
                hlerp(*h.get(i.checked_sub(1)?)?, *h.get(i)?, a)
            };
            out.push(pt);
        }
        let mut knots = self.knots.clone();
        knots.insert(k + 1, t);
        Some(Spline::from_homogeneous(p, knots, &out, self.is_rational()))
    }

    /// Cut at `t` (inserting it to multiplicity `degree`); either side may be invalid when `t`
    /// is at or beyond an end.
    fn split_raw(&self, t: f64) -> Option<(Spline, Spline)> {
        let same = |k: &f64| (*k - t).abs() < 1e-12;
        let mut s = self.clone();
        s.fit.clear();
        let mut guard = 0;
        while s.knots.iter().filter(|k| same(k)).count() < s.degree && guard < MAX_SPLIT_INSERTS {
            s = s.insert_knot(t)?;
            guard += 1;
        }
        let p = s.degree;
        if s.knots.iter().filter(|k| same(k)).count() != p {
            return None;
        }
        let first = s.knots.iter().position(same)?;
        let mut lk = s.knots.get(..first)?.to_vec();
        lk.extend(std::iter::repeat_n(t, p + 1));
        let lc = s.control.get(..first)?.to_vec();
        let lw = if s.weights.is_empty() { Vec::new() } else { s.weights.get(..first)?.to_vec() };
        let rs = first.checked_sub(1)?;
        let mut rk = vec![t; p + 1];
        rk.extend(s.knots.get(first + p..)?.iter().copied());
        let rc = s.control.get(rs..)?.to_vec();
        let rw = if s.weights.is_empty() { Vec::new() } else { s.weights.get(rs..)?.to_vec() };
        Some((
            Spline { degree: p, knots: lk, control: lc, weights: lw, ..Spline::default() },
            Spline { degree: p, knots: rk, control: rc, weights: rw, ..Spline::default() },
        ))
    }

    /// Split at parameter `t` into (before, after). `None` at the ends or on invalid input.
    pub fn split_at(&self, t: f64) -> Option<(Spline, Spline)> {
        let (lo, hi) = self.domain();
        if !(t > lo + 1e-12 && t < hi - 1e-12) {
            return None;
        }
        let (l, r) = self.split_raw(t)?;
        (l.is_valid() && r.is_valid()).then_some((l, r))
    }

    /// Whether every weight is finite and positive (a spline without weights has none that
    /// isn't). The curve over a knot span then lies within the control points that shape the
    /// span, and so does every piece cut from it.
    pub fn weights_positive(&self) -> bool {
        self.weights.iter().all(|w| w.is_finite() && *w > 0.0)
    }

    /// The open piece between parameters `a < b`.
    ///
    /// A cut within 1e-12 of an end of the range is left out, two cuts that close give `None`,
    /// and a knot that close to a cut is taken for it (`split_raw`). That 1e-12 is a distance in
    /// parameter, whatever the length of the range. BREAK on a spline (`cut_between` in the
    /// engine) counts on that: it scales the knots up until its cuts are clear of each other and
    /// of the knots by more than it. A tolerance relative to the range would scale along with
    /// the knots and undo that.
    pub fn sub_between(&self, a: f64, b: f64) -> Option<Spline> {
        let (lo, hi) = self.domain();
        let mut s = self.clone();
        s.fit.clear();
        s.closed = false;
        if b < hi - 1e-12 {
            s = s.split_at(b)?.0;
        }
        if a > lo + 1e-12 {
            s = s.split_at(a)?.1;
        }
        Some(s)
    }

    /// The same curve with clamped ends (end knots repeated degree + 1 times), so it starts and
    /// ends on its first and last control points. Fit data is dropped.
    pub fn clamped(&self) -> Option<Spline> {
        if !self.is_valid() {
            return None;
        }
        let p = self.degree;
        let (lo, hi) = self.domain();
        let mut s = self.clone();
        s.fit.clear();
        s.fit_opts = crate::FitOptions::default();
        if !s.knots.get(..=p).is_some_and(|k| k.iter().all(|x| (*x - lo).abs() < 1e-12)) {
            s = s.split_raw(lo)?.1;
        }
        let n = s.control.len();
        if !s.knots.get(n..).is_some_and(|k| k.iter().all(|x| (*x - hi).abs() < 1e-12)) {
            s = s.split_raw(hi)?.0;
        }
        s.closed = self.closed;
        s.is_valid().then_some(s)
    }

    /// [`Spline::clamped`] with no tolerance in parameter: only a knot equal to an end of the
    /// range counts as one at that end, so a knot close by, however close, is left what it is.
    /// The result is open, without fit data. `None` on an invalid spline, one too large to take
    /// another knot, or one whose new control points aren't finite.
    pub fn clamped_exactly(&self) -> Option<Spline> {
        if !self.is_valid() {
            return None;
        }
        let p = self.degree;
        let (lo, hi) = self.domain();
        let mut s = self.clone();
        for end in [lo, hi] {
            // With `degree` knots at an end the curve there is on a control point.
            for _ in s.knots.iter().filter(|k| **k == end).count()..p {
                s = s.insert_knot(end)?;
            }
        }
        // What shapes the range: the control points from the one the curve starts on to the one
        // it ends on, and the knots between the two ends.
        let after_lo = s.knots.partition_point(|k| *k <= lo);
        let before_hi = s.knots.partition_point(|k| *k < hi);
        let shaping = after_lo.checked_sub(p + 1)?..before_hi;
        let mut knots = vec![lo; p + 1];
        knots.extend_from_slice(s.knots.get(after_lo..before_hi)?);
        knots.extend(std::iter::repeat_n(hi, p + 1));
        let control = s.control.get(shaping.clone())?.to_vec();
        let weights = if s.weights.is_empty() { Vec::new() } else { s.weights.get(shaping)?.to_vec() };
        let s = Spline { degree: p, knots, control, weights, ..Spline::default() };
        (s.is_valid() && s.control.iter().all(|c| c.is_finite())).then_some(s)
    }

    /// Reversed direction: control points, weights, fit points and knots (and the fit end
    /// tangents swap ends and turn round). A closed spline still starts at its first fit point.
    pub fn reversed(&self) -> Spline {
        let (lo, hi) = (self.knots.first().copied().unwrap_or(0.0), self.knots.last().copied().unwrap_or(1.0));
        Spline {
            degree: self.degree,
            knots: self.knots.iter().rev().map(|k| lo + hi - k).collect(),
            control: self.control.iter().rev().copied().collect(),
            weights: self.weights.iter().rev().copied().collect(),
            fit: if self.closed { reversed_loop(&self.fit) } else { self.fit.iter().rev().copied().collect() },
            closed: self.closed,
            fit_opts: crate::FitOptions {
                start_tangent: self.fit_opts.end_tangent.map(|t| -t),
                end_tangent: self.fit_opts.start_tangent.map(|t| -t),
                ..self.fit_opts
            },
        }
    }

    /// Bézier decomposition: the homogeneous control points of each polynomial piece
    /// (degree + 1 each) and the parameter breaks between them (pieces + 1 values).
    fn bezier_pieces(&self) -> Option<(Vec<Vec<H>>, Vec<f64>)> {
        let mut s = self.clamped()?;
        let p = s.degree;
        if p > MAX_EDIT_DEGREE {
            return None;
        }
        let (lo, hi) = s.domain();
        let mut interior: Vec<f64> = s.knots.iter().copied().filter(|k| *k > lo + 1e-12 && *k < hi - 1e-12).collect();
        interior.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
        if (interior.len() + 1).saturating_mul(p) >= MAX_DECOMPOSED {
            return None;
        }
        for &u in &interior {
            let mut guard = 0;
            while s.knots.iter().filter(|k| (**k - u).abs() < 1e-12).count() < p && guard <= MAX_EDIT_DEGREE {
                s = s.insert_knot(u)?;
                guard += 1;
            }
        }
        let h = s.homogeneous();
        let pieces = interior.len() + 1;
        // A knot of multiplicity above the degree (a break in the curve) leaves extra points.
        if h.len() != pieces * p + 1 {
            return None;
        }
        let segs = (0..pieces).map(|j| h.get(j * p..=j * p + p).map(<[H]>::to_vec)).collect::<Option<Vec<_>>>()?;
        let mut breaks = vec![lo];
        breaks.extend(interior);
        breaks.push(hi);
        Some((segs, breaks))
    }

    /// The same curve at a higher (or equal) degree, clamped.
    pub fn elevated(&self, degree: usize) -> Option<Spline> {
        if degree < self.degree || degree > MAX_EDIT_DEGREE {
            return None;
        }
        if degree == self.degree {
            return self.clamped();
        }
        let (pieces, breaks) = self.bezier_pieces()?;
        let mut out: Vec<H> = Vec::with_capacity(pieces.len() * degree + 1);
        for (j, pc) in pieces.iter().enumerate() {
            let mut q = pc.clone();
            while q.len() < degree + 1 {
                q = elevate_bezier(&q);
            }
            out.extend(q.into_iter().skip(usize::from(j > 0)));
        }
        let mut s = Spline::from_homogeneous(degree, bezier_knots(&breaks, degree), &out, self.is_rational());
        s.closed = self.closed;
        s.is_valid().then_some(s)
    }

    /// `other` joined on at this spline's end (its start should lie on this end; the shared
    /// point becomes their midpoint). Degrees are matched by elevation, weights rescaled so the
    /// junction carries one weight, and `other`'s parameters follow on at a similar speed. The
    /// junction is a knot of multiplicity `degree`, so the curve passes through it exactly.
    #[expect(
        clippy::many_single_char_names,
        reason = "Spline joining keeps the two curves, homogeneous points and knot spans in standard short notation."
    )]
    pub fn joined(&self, other: &Spline) -> Option<Spline> {
        let deg = self.degree.max(other.degree);
        let a = self.elevated(deg)?;
        let b = other.elevated(deg)?;
        let (ha, hb) = (a.homogeneous(), b.homogeneous());
        let (la, fb) = (*ha.last()?, *hb.first()?);
        let scale = if fb.1.abs() > 1e-300 { la.1 / fb.1 } else { 1.0 };
        if !(scale.is_finite() && scale > 0.0) || ha.len() + hb.len() > MAX_DECOMPOSED * 2 {
            return None;
        }
        let ((alo, ahi), (blo, bhi)) = (a.domain(), b.domain());
        let speed = (ahi - alo) / poly_len(&a.control).max(EPS);
        let span = poly_len(&b.control) * speed;
        let k = if span.is_finite() && span > 1e-12 && bhi - blo > 1e-300 { span / (bhi - blo) } else { 1.0 };
        let mut knots: Vec<f64> = a.knots.get(..a.knots.len().checked_sub(1)?)?.to_vec();
        knots.extend(b.knots.get(deg + 1..)?.iter().map(|u| ahi + (u - blo) * k));
        let mid = hpoint(la).mid(hpoint(fb));
        let mut h = ha;
        if let Some(l) = h.last_mut() {
            *l = (mid * l.1, l.1);
        }
        h.extend(hb.iter().skip(1).map(|x| (x.0 * scale, x.1 * scale)));
        let s = Spline::from_homogeneous(deg, knots, &h, a.is_rational() || b.is_rational());
        (s.is_valid() && s.control.iter().all(|c| c.is_finite())).then_some(s)
    }

    /// A straight line from `a` to `b` as a clamped spline of `degree` (evenly spaced control
    /// points, parameter = distance).
    #[expect(clippy::cast_precision_loss, reason = "The degree is clamped by MAX_EDIT_DEGREE (25), so every control index is exact as f64.")]
    pub fn from_line(a: Vec2, b: Vec2, degree: usize) -> Spline {
        let p = degree.clamp(1, MAX_EDIT_DEGREE);
        let control = (0..=p).map(|i| a.lerp(b, i as f64 / p as f64)).collect();
        let len = a.dist(b);
        let hi = if len.is_finite() && len > 1e-12 { len } else { 1.0 };
        let mut knots = vec![0.0; p + 1];
        knots.extend(std::iter::repeat_n(hi, p + 1));
        Spline { degree: p, knots, control, ..Spline::default() }
    }

    /// The elliptical arc `center + u·cos θ + v·sin θ` for θ from `start` over `sweep` (negative
    /// runs clockwise) as an exact rational quadratic spline, in pieces of at most a quarter
    /// turn. Circular arcs are the case `|u| = |v|`, `u ⟂ v`.
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::many_single_char_names,
        reason = "Conic decomposition uses one to four pieces and standard parametric notation, so all piece indices are exact as f64."
    )]
    pub fn from_conic_arc(center: Vec2, u: Vec2, v: Vec2, start: f64, sweep: f64) -> Option<Spline> {
        if !(start.is_finite() && sweep.is_finite() && center.is_finite() && u.is_finite() && v.is_finite())
            || sweep.abs() < 1e-12
            || sweep.abs() > TAU + 1e-9
            || u.cross(v).abs() < 1e-300
        {
            return None;
        }
        let k = ((sweep.abs() / FRAC_PI_2) - 1e-9).ceil().clamp(1.0, 4.0) as usize;
        let d = sweep / k as f64;
        let at = |t: f64| center + u * t.cos() + v * t.sin();
        let w = (d / 2.0).cos();
        let mut control = vec![at(start)];
        let mut weights = vec![1.0];
        for i in 0..k {
            let a0 = start + d * i as f64;
            let m = a0 + d / 2.0;
            control.push(center + (u * m.cos() + v * m.sin()) / w);
            weights.push(w);
            control.push(at(a0 + d));
            weights.push(1.0);
        }
        let step = (d.abs() * (u.len() + v.len()) / 2.0).max(1e-9);
        let breaks: Vec<f64> = (0..=k).map(|i| step * i as f64).collect();
        let s = Spline { degree: 2, knots: bezier_knots(&breaks, 2), control, weights, ..Spline::default() };
        s.is_valid().then_some(s)
    }

    /// An ellipse or elliptical arc as an exact rational spline (counter-clockwise).
    pub fn from_ellipse(e: &Ellipse) -> Option<Spline> {
        let s = Spline::from_conic_arc(e.center, e.major, e.minor(), e.start, e.sweep())?;
        Some(Spline { closed: e.is_full(), ..s })
    }

    /// Run the spline on in a straight line along its end tangent by `dist` > 0: past the end
    /// (`at_end`) or before the start. The result is clamped, open and has no fit data.
    pub fn extended(&self, at_end: bool, dist: f64) -> Option<Spline> {
        if !(dist.is_finite() && dist > 0.0) || self.closed {
            return None;
        }
        let s = self.clamped()?;
        let (lo, hi) = s.domain();
        let t = if at_end { hi } else { lo };
        let e = s.eval(t);
        let dir = s.unit_tangent(t) * if at_end { 1.0 } else { -1.0 };
        if dir == Vec2::ZERO {
            return None;
        }
        let far = e + dir * dist;
        if at_end { s.joined(&Spline::from_line(e, far, s.degree)) } else { Spline::from_line(far, e, s.degree).joined(&s) }
    }

    /// Integration intervals for arc length between `a < b`: each knot span cut in four.
    fn length_intervals(&self, a: f64, b: f64) -> Vec<(f64, f64)> {
        let mut cuts = vec![a];
        cuts.extend(self.knots.iter().copied().filter(|k| *k > a && *k < b));
        cuts.push(b);
        cuts.dedup_by(|x, y| (*x - *y).abs() < MIN_LENGTH_SPAN);
        let mut out = Vec::with_capacity(cuts.len() * 4);
        for w in cuts.windows(2) {
            let (Some(&x0), Some(&x1)) = (w.first(), w.get(1)) else { continue };
            for i in 0..4 {
                out.push((x0 + (x1 - x0) * f64::from(i) / 4.0, x0 + (x1 - x0) * f64::from(i + 1) / 4.0));
            }
        }
        out
    }

    /// Arc length of one integration panel, at [`Spline::velocity`] (so an overflowing speed shows
    /// as a non-finite length, not as 0). The spline is validated once by the callers
    /// ([`Spline::integrated_length`]/[`Spline::param_at_length`]) before any panel is measured,
    /// to avoid re-scanning the knots per sample.
    fn panel_length(&self, a: f64, b: f64) -> f64 {
        self.panel_estimate(a, b).value
    }

    fn panel_estimate(&self, a: f64, b: f64) -> Integral {
        let speed = |t: f64| self.velocity(t).len();
        // adaptive_gauss measures against 1e-10 of `floor`: the absolute floor, scaled up to that.
        gauss_estimate(a, b, gauss(a, b, speed), &speed, MAX_GAUSS_DEPTH, self.length_floor(a, b) * 1e10)
    }

    /// The absolute length error below which the panel [a, b] counts as converged: rounding of the
    /// coordinates of the control points that shape it (1e-15 of the largest), so a distant control
    /// point does not relax the tolerance. Costs one span's control points, not the whole spline.
    fn length_floor(&self, a: f64, b: f64) -> f64 {
        let Some(n) = self.control.len().checked_sub(1) else { return 0.0 };
        let span = find_span(n, self.degree, f64::midpoint(a, b), &self.knots);
        let first = span.saturating_sub(self.degree);
        let last = span.min(n);
        let local = self.control.get(first..=last).unwrap_or_default();
        // A control point's pull on the curve is its coordinate times its share of the weight, so a
        // far point of tiny weight does not loosen the floor. Magnitudes, since negating every weight
        // leaves the curve unchanged.
        let heaviest = (first..=last).map(|i| self.weight(i).abs()).fold(f64::MIN_POSITIVE, f64::max);
        1e-15
            * local.iter().enumerate().map(|(k, c)| c.x.abs().max(c.y.abs()) * (self.weight(first + k).abs() / heaviest).min(1.0)).fold(0.0, f64::max)
    }

    /// ∫ ((x − o.x) dy − (y − o.y) dx) / 2 from parameter `a` to `b`, `o` being `origin`: the
    /// signed area the curve sweeps as seen from `origin` (adaptive Gauss–Legendre over each knot
    /// span, as for the arc length). From the start point, a whole spline's term is the area it
    /// encloses with the chord back from its end.
    pub fn area_term_between(&self, a: f64, b: f64, origin: Vec2) -> f64 {
        if !self.is_valid() || !(a.is_finite() && b.is_finite() && origin.x.is_finite() && origin.y.is_finite()) {
            return 0.0;
        }
        let (lo, hi) = self.domain();
        let (a, b, sign) = if a <= b { (a, b, 1.0) } else { (b, a, -1.0) };
        let (a, b) = (a.clamp(lo, hi), b.clamp(lo, hi));
        let f = |t: f64| {
            // Validated once above: no per-sample validity scan (it walks the knots).
            let (p, d) = (self.eval_valid(t, lo, hi) - origin, self.derivative_unchecked(t));
            (p.x * d.y - p.y * d.x) / 2.0
        };
        // A panel sweeping next to no area is judged against the size of the whole curve.
        let size = self.control.iter().map(|c| c.dist(origin)).fold(0.0, f64::max);
        let spans = self.length_intervals(lo, hi).len().max(1);
        let floor = 1e-3 * size * size / spans as f64;
        let s: f64 = self.length_intervals(a, b).into_iter().map(|(x, y)| adaptive_gauss(x, y, gauss(x, y, f), &f, MAX_GAUSS_DEPTH, floor)).sum();
        if s.is_finite() { sign * s } else { 0.0 }
    }

    /// Arc length between parameters `a` and `b` (adaptive Gauss–Legendre over each knot span).
    pub fn length_between(&self, a: f64, b: f64) -> f64 {
        let l = self.integrated_length(a, b);
        if l.is_finite() { l } else { 0.0 }
    }

    /// Arc length of the whole spline.
    pub fn length(&self) -> f64 {
        let (lo, hi) = self.domain();
        self.length_between(lo, hi)
    }

    /// Arc length of the whole spline, or `None` when it is past f64's range, where
    /// [`Spline::length`] reads 0. An invalid spline's is 0.
    pub fn checked_length(&self) -> Option<f64> {
        let (lo, hi) = self.domain();
        let l = self.integrated_length(lo, hi);
        l.is_finite().then_some(l)
    }

    /// True if an active knot span is merged by length integration (a positive
    /// width below 1e-15), or rounding loses samples in its first or last panel.
    /// Repeated knots and knots outside the domain do not count.
    pub fn has_short_length_span(&self) -> bool {
        self.indexed_knot_spans().any(|(_, a, b)| {
            // Four initial panels, each compared with its two halves.
            let step = (b - a) / 8.0;
            b - a < MIN_LENGTH_SPAN || !resolved_panel(a, a + step) || !resolved_panel(b - step, b)
        })
    }

    /// Arc length for display. Unlike [`Self::checked_length`], returns `None`
    /// for an empty or unresolved domain or a panel that fails to converge.
    /// Rational curves need one finite weight per control point, all of one
    /// sign. Each magnitude must exceed both the derivative cutoff (1e-300)
    /// and one `f64::EPSILON` times the largest magnitude.
    pub fn converged_length(&self) -> Option<f64> {
        if !self.is_valid() || self.has_short_length_span() || (!self.weights.is_empty() && self.weights.len() != self.control.len()) {
            return None;
        }
        // A denominator near zero makes the derivative read zero. A weight
        // lost to rounding beside the largest can also hide a narrow turn
        // from both quadrature estimates, so even their agreement is unsafe.
        // Negating every weight leaves the curve unchanged.
        let negative = self.weights.first().is_some_and(|w| w.is_sign_negative());
        let largest = self.weights.iter().map(|w| w.abs()).fold(0.0, f64::max);
        let floor = MIN_WEIGHT_SUM.max(largest * f64::EPSILON);
        if self.weights.iter().any(|w| !w.is_finite() || w.is_sign_negative() != negative || w.abs() <= floor) {
            return None;
        }
        // A common factor cancels in the curve but can overflow or erase
        // all coordinate-weight products in the derivative. The floor above
        // bounds the rescaled weights to [1, 1/ε), also suitable for Bézier
        // extraction. Leave editing operations and the source spline alone.
        if let Some(least) = self.weights.iter().map(|w| w.abs()).reduce(f64::min)
            && (negative || least != 1.0)
        {
            return Self {
                degree: self.degree,
                knots: self.knots.clone(),
                control: self.control.clone(),
                weights: self.weights.iter().map(|w| w.abs() / least).collect(),
                ..Self::default()
            }
            .display_length();
        }
        self.display_length()
    }

    // The denominator W blends adjacent weights on the degree-(p−1) basis.
    // Its derivative uses the same basis on p Δw / (U[i+p]−U[i]). Bound
    // |(log W)'| term by term, permitting at most a doubling between any
    // point and a quadrature sample, even with nonuniform knot spacing.
    fn weight_reach(&self, j: usize) -> Option<f64> {
        if self.weights.is_empty() {
            return Some(f64::INFINITY);
        }
        let weights = self.weights.get(j..=j + self.degree)?;
        let mut reach = f64::INFINITY;
        for (offset, pair) in weights.windows(2).enumerate() {
            let i = j + offset + 1;
            let width = self.knots.get(i + self.degree)? - self.knots.get(i)?;
            let change = (pair[1] - pair[0]).abs() / pair[0].min(pair[1]);
            if change > 0.0 {
                reach = reach.min(width / change);
            }
        }
        Some(reach * (std::f64::consts::LN_2 / f64::from(u32::try_from(self.degree).ok()?)))
    }

    /// The two quadrature estimates can agree after missing the same rapid
    /// start or end. Use the same split allowance as the Bézier checks.
    pub(crate) fn display_panel(&self, a: f64, b: f64, reach: f64, splits: &mut usize) -> Option<f64> {
        if samples_cover(a, b, reach) {
            let panel = self.panel_estimate(a, b);
            return panel.converged.then_some(panel.value);
        }
        // Ten checked nodes cover at most twenty radii per panel.
        let mid = f64::midpoint(a, b);
        let panels = 1.0 + f64::from(u32::try_from(*splits).ok()?);
        if *splits == 0 || !(a < mid && mid < b) || b - a > 20.0 * reach * panels {
            return None;
        }
        *splits -= 1;
        Some(self.display_panel(a, mid, reach, splits)? + self.display_panel(mid, b, reach, splits)?)
    }

    fn display_length(&self) -> Option<f64> {
        let (lo, hi) = self.domain();
        if !(lo.is_finite() && hi.is_finite() && lo < hi) {
            return None;
        }
        let quadratic = self.degree == 2 && self.weights.iter().all(|w| *w == 1.0);
        // length_intervals gives four panels per nonempty span. Short spans
        // that could disappear when forming these groups were rejected above.
        let mut panels = self.length_intervals(lo, hi).into_iter();
        // At most 128 extra splits over the whole spline. These
        // checks also run for a selection of many curves on the UI thread.
        let mut splits = 128;
        let mut length = 0.0;
        for span in self.indexed_knot_spans() {
            let reach = self.weight_reach(span.0)?;
            let mut estimate = 0.0;
            for _ in 0..4 {
                let (mut a, b) = panels.next()?;
                // A reversal a fraction f from an end adds at most 4f² of the
                // panel length (unit width and velocity slope: f² added, at least
                // 1/4 in all). Keep this two orders below the 1e-10 tolerance.
                let margin = (b - a) * 5e-7;
                if quadratic && let Some(offset) = self.quadratic_turn_offset(a, b, margin) {
                    let turn = a + offset;
                    let can_measure = |lo, hi| {
                        let mid = f64::midpoint(lo, hi);
                        resolved_panel(lo, mid) && resolved_panel(mid, hi)
                    };
                    if ((turn - a) - offset).abs() > margin || !can_measure(a, turn) || !can_measure(turn, b) {
                        return None;
                    }
                    estimate += self.display_panel(a, turn, reach, &mut splits)?;
                    a = turn;
                }
                estimate += self.display_panel(a, b, reach, &mut splits)?;
            }
            length += if quadratic || (self.degree == 1 && self.weights.is_empty()) {
                estimate
            } else {
                self.check_span_length(span, estimate, reach, &mut splits)?
            };
        }
        length.is_finite().then_some(length)
    }

    /// On a polynomial quadratic span the velocity is affine. Split at its
    /// minimum magnitude before sampling: a reversal gives speed a corner
    /// that can defeat convergence or fall outside both rules' samples.
    fn quadratic_turn_offset(&self, a: f64, b: f64, margin: f64) -> Option<f64> {
        // Interior samples stay on this span even at a repeated knot.
        let mid = f64::midpoint(a, b);
        let left = f64::midpoint(a, mid);
        let right = f64::midpoint(mid, b);
        let velocity = self.velocity(left);
        let change = self.velocity(right) - velocity;
        let size = change.len();
        if size == 0.0 {
            return None;
        }
        // Compute the gap locally: with a large knot offset even a significant
        // turn can round to a panel boundary when converted back to a parameter.
        let width = b - a;
        let offset = (left - a) - (right - left) * (velocity.dot(change / size) / size);
        (offset > margin && width - offset > margin).then_some(offset)
    }

    /// Arc length between `a` and `b`, infinite or NaN when it overflows (the length, or the speed
    /// along the way); 0 for an invalid spline or a non-finite parameter.
    fn integrated_length(&self, a: f64, b: f64) -> f64 {
        if !(self.is_valid() && a.is_finite() && b.is_finite()) {
            return 0.0;
        }
        let (lo, hi) = self.domain();
        let (a, b) = (a.min(b).clamp(lo, hi), a.max(b).clamp(lo, hi));
        self.length_intervals(a, b).into_iter().map(|(x, y)| self.panel_length(x, y)).sum()
    }

    /// The parameter `len` along the curve from parameter `from` (forward for positive `len`,
    /// backward for negative), clamped to the domain. `None` when the length along the way
    /// overflows (where [`Spline::checked_length`] is `None`).
    pub fn param_at_length(&self, from: f64, len: f64) -> Option<f64> {
        let (lo, hi) = self.domain();
        if !self.is_valid() {
            // Checked before `clamp`: an invalid spline's bounds may be reversed or NaN.
            return Some(if from.is_finite() { from } else { lo });
        }
        let from = if from.is_finite() { from.clamp(lo, hi) } else { lo };
        if !len.is_finite() || len == 0.0 {
            return Some(from);
        }
        let (a, b, target) = if len > 0.0 { (from, hi, len) } else { (lo, from, -len) };
        let mut ivs = self.length_intervals(a, b);
        if len < 0.0 {
            ivs.reverse();
        }
        let mut acc = 0.0;
        for (x0, x1) in ivs {
            let l = self.panel_length(x0, x1);
            if !(acc + l).is_finite() {
                return None;
            }
            if acc + l >= target && l > 0.0 {
                // Bisect inside this interval, measuring from its near end.
                let rest = target - acc;
                let (near, far) = if len > 0.0 { (x0, x1) } else { (x1, x0) };
                let (mut s0, mut s1) = (near, far);
                for _ in 0..60 {
                    let m = f64::midpoint(s0, s1);
                    let lm = self.panel_length(near.min(m), near.max(m));
                    if lm < rest {
                        s0 = m;
                    } else {
                        s1 = m;
                    }
                }
                return Some(f64::midpoint(s0, s1));
            }
            acc += l;
        }
        Some(if len > 0.0 { hi } else { lo })
    }
}

impl Ellipse {
    /// dP/dθ at parameter `t`.
    pub fn derivative(&self, t: f64) -> Vec2 {
        self.minor() * t.cos() - self.major * t.sin()
    }

    /// Arc length from parameter `t0` counter-clockwise over `sweep` (radians, >= 0).
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "The quadrature panel count is clamped to 1..=512, so panel indices are nonnegative and exact as f64."
    )]
    pub fn arc_length_from(&self, t0: f64, sweep: f64) -> f64 {
        if !(t0.is_finite() && sweep.is_finite()) || sweep <= 0.0 {
            return 0.0;
        }
        let n = ((sweep / TAU) * 128.0).ceil().clamp(1.0, 512.0) as usize;
        let h = sweep / n as f64;
        // Each panel halved where it needs it: a flat ellipse turns sharply at its ends.
        let speed = |t: f64| self.derivative(t).len();
        let l: f64 = (0..n)
            .map(|i| {
                let (a, b) = (t0 + h * i as f64, t0 + h * (i + 1) as f64);
                adaptive_gauss(a, b, gauss(a, b, speed), &speed, MAX_GAUSS_DEPTH, 0.0)
            })
            .sum();
        if l.is_finite() { l } else { 0.0 }
    }

    /// Arc length of the ellipse or elliptical arc.
    pub fn length(&self) -> f64 {
        self.arc_length_from(self.start, self.sweep())
    }

    /// The parameter reached `len` along the ellipse from `t0`: counter-clockwise for positive
    /// `len`, clockwise for negative. `None` for a whole turn or more, or degenerate input.
    pub fn param_at_length(&self, t0: f64, len: f64) -> Option<f64> {
        let full = self.arc_length_from(0.0, TAU);
        if !(t0.is_finite() && len.is_finite() && full > EPS) || len.abs() >= full {
            return None;
        }
        let target = len.abs();
        let along = |s: f64| if len >= 0.0 { self.arc_length_from(t0, s) } else { self.arc_length_from(t0 - s, s) };
        let (mut a, mut b) = (0.0, TAU);
        for _ in 0..80 {
            let m = f64::midpoint(a, b);
            if along(m) < target {
                a = m;
            } else {
                b = m;
            }
        }
        let s = f64::midpoint(a, b);
        Some(if len >= 0.0 { t0 + s } else { t0 - s })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A constant spline's speed is rounding noise: the integration accepts it at once rather than
    /// halving to the depth cap (1,024 panels per knot span).
    #[test]
    fn noise_speed_converges_with_the_absolute_floor() {
        let calls = std::cell::Cell::new(0usize);
        let noise = |t: f64| {
            calls.set(calls.get() + 1);
            1e-16 * (t * 977.0).sin().abs()
        };
        let l = adaptive_gauss(0.0, 1.0, gauss(0.0, 1.0, noise), &noise, MAX_GAUSS_DEPTH, 1e-5);
        assert!(l < 1e-15 && calls.get() < 100, "{l} {}", calls.get());
        let c = Spline::from_control(vec![Vec2::new(1e6, 1e6); 5], 3);
        assert!(c.length() < 1e-6);
    }

    #[test]
    fn a_low_weight_control_point_does_not_relax_the_floor() {
        let mut s = Spline::from_control(vec![Vec2::new(0.0, 0.0), Vec2::new(1e13, 0.0), Vec2::new(0.0, 0.0)], 2);
        s.knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        s.weights = vec![1.0, 1e-13, 0.25];
        let floor = s.length_floor(0.0, 1.0);
        assert!(floor <= 1.5e-15, "{floor}");
    }

    /// A distant control point does not relax the tolerance of a span it does not shape.
    #[test]
    fn the_error_floor_is_local_to_the_span() {
        let mut s =
            Spline::from_control(vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.2, 0.0), Vec2::new(1e13, 0.0), Vec2::new(1e13, 0.0)], 2);
        s.knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0];
        let got = s.length_between(0.0, 1.0);
        assert!((got - 41.0 / 45.0).abs() < 1e-9, "{got}");
    }

    fn cubic() -> Spline {
        Spline::from_control(vec![Vec2::new(0.0, 0.0), Vec2::new(3.0, 3.0), Vec2::new(6.0, -3.0), Vec2::new(9.0, 0.0), Vec2::new(12.0, 2.0)], 3)
    }

    /// The previous implementation (two heap-allocated bases), kept as the oracle for the
    /// allocation-free `derivative_unchecked`.
    impl Spline {
        fn derivative_unchecked_old(&self, t: f64) -> Vec2 {
            let p = self.degree;
            let Some(n) = self.control.len().checked_sub(1) else { return Vec2::ZERO };
            let (lo, hi) = self.domain();
            let t = if t.is_finite() { t.clamp(lo, hi) } else { lo };
            let span = find_span(n, p, t, &self.knots);
            let nb = basis(span, t, p, &self.knots);
            let nd = basis(span, t, p - 1, &self.knots);
            let k = |i: usize| self.knots.get(i).copied().unwrap_or(0.0);
            let ratio = |num: Option<&f64>, den: f64| if den.abs() > 1e-300 { num.copied().unwrap_or(0.0) / den } else { 0.0 };
            let (mut a, mut w, mut da, mut dw) = (Vec2::ZERO, 0.0, Vec2::ZERO, 0.0);
            for j in 0..=p {
                let Some(i) = (span + j).checked_sub(p) else { continue };
                let Some(c) = self.control.get(i) else { continue };
                let wi = self.weight(i);
                let n0 = nb.get(j).copied().unwrap_or(0.0);
                // N'_{i,p} = p (N_{i,p-1} / (u_{i+p} - u_i) - N_{i+1,p-1} / (u_{i+p+1} - u_{i+1})).
                let left = if j >= 1 { ratio(nd.get(j - 1), k(i + p) - k(i)) } else { 0.0 };
                let right = if j < p { ratio(nd.get(j), k(i + p + 1) - k(i + 1)) } else { 0.0 };
                let dn = p as f64 * (left - right);
                a += *c * (n0 * wi);
                w += n0 * wi;
                da += *c * (dn * wi);
                dw += dn * wi;
            }
            if w.abs() < 1e-300 {
                return Vec2::ZERO;
            }
            let d = (da - a / w * dw) / w;
            if d.is_finite() { d } else { Vec2::ZERO }
        }
    }

    struct XorShift(u64);
    impl XorShift {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn unit(&mut self) -> f64 {
            (self.next() >> 11) as f64 / (1u64 << 53) as f64
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    /// A valid random spline of degree `p`: clamped or unclamped knots, repeated interior knots,
    /// and non-rational, rational or zero/negative weights.
    fn random_spline(r: &mut XorShift, p: usize) -> Spline {
        let n = p + 1 + r.below(8);
        let control = (0..n).map(|_| Vec2::new(r.unit() * 100.0 - 50.0, r.unit() * 100.0 - 50.0)).collect();
        let total = n + p + 1;
        let mut knots: Vec<f64> =
            (0..total).map(|_| (r.unit() * 8.0).floor() * if r.below(3) == 0 { 0.5 } else { 1.0 } + r.unit() * f64::from(r.below(2) == 0)).collect();
        knots.sort_by(f64::total_cmp);
        if r.below(2) == 0 {
            // Clamp both ends.
            let (lo, hi) = (knots[p], knots[n]);
            knots[..=p].fill(lo);
            knots[n..].fill(hi);
        }
        let weights = match r.below(4) {
            0 => Vec::new(),
            1 => (0..n).map(|_| 0.2 + r.unit() * 4.0).collect(),
            2 => (0..n).map(|_| if r.below(5) == 0 { 0.0 } else { r.unit() * 2.0 - 0.5 }).collect(),
            _ => (0..n).map(|_| 1.0 + r.unit() * 1e-9).collect(),
        };
        Spline { degree: p, knots, control, weights, ..Spline::default() }
    }

    fn bits(v: Vec2) -> (u64, u64) {
        (v.x.to_bits(), v.y.to_bits())
    }

    #[test]
    fn derivative_is_bit_identical_to_the_heap_implementation() {
        let mut r = XorShift(0x9E37_79B9_7F4A_7C15);
        let mut zero_results = 0usize;
        for p in 1..=12usize {
            let mut compared = 0usize;
            for _ in 0..400 {
                let s = random_spline(&mut r, p);
                if !s.is_valid() {
                    continue;
                }
                let (lo, hi) = s.domain();
                let mut ts = vec![lo, hi, 0.5 * (lo + hi), lo - 1.0, hi + 1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
                ts.extend(s.knots.iter().copied());
                ts.extend(s.knots.iter().map(|k| k.next_up()));
                ts.extend(s.knots.iter().map(|k| k.next_down()));
                ts.extend((0..8).map(|_| lo + (hi - lo) * r.unit()));
                for t in ts {
                    let (new, old) = (s.derivative_unchecked(t), s.derivative_unchecked_old(t));
                    assert_eq!(bits(new), bits(old), "degree {p}, t = {t}, knots {:?}, weights {:?}", s.knots, s.weights);
                    compared += 1;
                    zero_results += usize::from(old == Vec2::ZERO);
                }
            }
            assert!(compared > 1000, "degree {p}: only {compared} comparisons ran");
        }
        // The zero-vector exits (vanishing weight sum, non-finite result) are exercised too.
        assert!(zero_results > 0);
    }

    #[test]
    fn derivative_dispatch_around_the_stack_limit_does_not_change_results() {
        // The last stack degree and the first heap degree both match the oracle on a clamped
        // uniform spline (the heap degree runs the unchanged old path; this checks the dispatch).
        for p in [MAX_STACK_DEGREE, MAX_STACK_DEGREE + 1] {
            let ctrl: Vec<Vec2> = (0..p + 4).map(|i| Vec2::new(i as f64, (i * i % 7) as f64)).collect();
            let s = Spline::from_control(ctrl, p);
            assert_eq!(s.degree, p);
            let (lo, hi) = s.domain();
            for i in 0..=50 {
                let t = lo + (hi - lo) * f64::from(i) / 50.0;
                assert_eq!(bits(s.derivative_unchecked(t)), bits(s.derivative_unchecked_old(t)), "degree {p}, t = {t}");
            }
        }
    }

    #[test]
    fn derivative_matches_finite_differences() {
        let mut s = cubic();
        s.weights = vec![1.0, 2.0, 0.5, 1.0, 1.5];
        let (lo, hi) = s.domain();
        for i in 1..20 {
            let t = lo + (hi - lo) * f64::from(i) / 20.0;
            let h = 1e-6;
            let fd = (s.eval(t + h) - s.eval(t - h)) / (2.0 * h);
            assert!(s.derivative(t).near(fd, 1e-4), "{t}: {:?} vs {fd:?}", s.derivative(t));
        }
        // Clamped end: the derivative points along the last control leg.
        assert!(s.unit_tangent(hi).near((Vec2::new(12.0, 2.0) - Vec2::new(9.0, 0.0)).normalized(), 1e-9));
    }

    /// Past a knot where the curve turns back, the distance to a point on that knot has two dips
    /// before the next sample. The refinement between the samples must not end in the far one.
    #[test]
    fn closest_param_is_no_further_off_than_the_sample_on_the_point() {
        let x = [-0.5, -0.250_000_5, -0.000_001, -0.000_000_5, 0.0, -1500.0, 997_000.0];
        let y = [0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 1.0];
        let s = Spline {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 0.499_999, 0.499_999, 0.5, 0.5, 1.0, 1.0, 1.0],
            control: x.iter().zip(y).map(|(x, y)| Vec2::new(*x, y)).collect(),
            ..Spline::default()
        };
        let on_knot = s.eval(0.5);
        let found = s.eval(s.closest_param(on_knot).unwrap().0);
        assert!(found.dist(on_knot) < 1e-9, "{found:?} for {on_knot:?}");
    }

    /// A point a little past a corner, on a knot span much shorter in parameter than the one
    /// before it. The span before the corner also comes nearer to the point than the corner
    /// does, and the search must not end there: the point is on the curve.
    #[test]
    fn closest_param_finds_a_point_just_past_a_corner_on_a_much_shorter_span() {
        let (corner, next) = (Vec2::new(20.0, 0.0), Vec2::new(60.0, 25.0));
        let s = Spline {
            degree: 1,
            knots: vec![0.0, 0.0, 0.5, 0.500_001, 1.0, 1.0],
            control: vec![Vec2::new(0.0, 40.0), corner, next, Vec2::new(100.0, 25.0)],
            ..Spline::default()
        };
        // Near the corner, where the corner is the best sample, and further on, where a sample
        // of the span before it is.
        for past in [0.6, 3.0] {
            let on_curve = corner + (next - corner).normalized() * past;
            let found = s.eval(s.closest_param(on_curve).unwrap().0);
            assert!(found.dist(on_curve) < 1e-6, "{found:?} for {on_curve:?}, {past} past the corner");
        }
    }

    /// A zigzag of many knot spans that each pass a few units from a point, then a last span
    /// that runs through it between two samples. The control points of every span lie around
    /// the point, so none can be left out for the number of spans before it.
    #[test]
    fn closest_param_searches_every_span_that_can_hold_the_point() {
        let zigzag = (0..66).map(|i| if i % 2 == 0 { Vec2::new(-100.0, 100.0) } else { Vec2::new(100.0, -90.0) });
        let s = Spline {
            degree: 1,
            knots: [0.0].into_iter().chain((0..=66).map(f64::from)).chain([66.0]).collect(),
            control: zigzag.chain([Vec2::new(-900.0, 810.0)]).collect(),
            ..Spline::default()
        };
        let on_curve = Vec2::new(0.0, 0.0);
        let found = s.eval(s.closest_param(on_curve).unwrap().0);
        assert!(found.dist(on_curve) < 1e-6, "{found:?} for {on_curve:?}");
    }

    /// A weighted span that comes near the point twice: it runs through the point early on,
    /// fast, between its first two samples, and passes 23 units from it later, slowly, where
    /// the nearest sample falls. The point it runs through is found.
    #[test]
    fn closest_param_finds_the_nearer_of_two_dips_on_one_span() {
        let control = [(-88.8, -70.4), (-78.1, -29.6), (-58.1, 65.9), (-26.5, -82.1), (-13.5, 50.0), (-0.5, -54.2), (23.4, -15.6)];
        let s = Spline {
            degree: 3,
            knots: vec![0.0, 0.0, 0.0, 0.0, 5.9e-13, 1.177e-6, 2.354e-6, 1.0, 1.0, 1.0, 1.0],
            weights: vec![0.88, 0.30, 2.80, 2.49, 1.82, 0.52, 2.47],
            control: control.iter().map(|(x, y)| Vec2::new(*x, *y)).collect(),
            ..Spline::default()
        };
        let on_curve = s.eval(2.8e-8);
        let found = s.eval(s.closest_param(on_curve).unwrap().0);
        assert!(found.dist(on_curve) < 1e-6, "{found:?} for {on_curve:?}");
    }

    /// A spline of very many knot spans. Every span is still looked at, so a
    /// point on a span near the end of the curve is found there, between two samples.
    #[test]
    fn closest_param_finds_a_point_on_a_late_span_of_a_spline_of_very_many_spans() {
        let spans = 5000_u32;
        let s = Spline {
            degree: 1,
            knots: [0.0].into_iter().chain((0..=spans).map(f64::from)).chain([f64::from(spans)]).collect(),
            control: (0..=spans).map(|i| Vec2::new(f64::from(i), f64::from(i % 2))).collect(),
            ..Spline::default()
        };
        let on_curve = s.eval(f64::from(spans) - 200.3);
        let found = s.eval(s.closest_param(on_curve).unwrap().0);
        assert!(found.dist(on_curve) < 1e-6, "{found:?} for {on_curve:?}");
    }

    #[test]
    fn split_and_sub_keep_the_curve() {
        let s = cubic();
        let (l, r) = s.split_at(0.4).unwrap();
        assert!(l.eval(l.domain().1).near(s.eval(0.4), 1e-12));
        assert!(r.eval(r.domain().0).near(s.eval(0.4), 1e-12));
        assert!(r.eval(0.7).near(s.eval(0.7), 1e-12));
        let m = s.sub_between(0.2, 0.6).unwrap();
        assert!(m.eval(m.domain().0).near(s.eval(0.2), 1e-12) && m.eval(m.domain().1).near(s.eval(0.6), 1e-12));
        assert!(s.split_at(0.0).is_none() && s.split_at(f64::NAN).is_none());
    }

    #[test]
    fn a_closed_fit_list_reverses_from_its_seam() {
        let (a, b, c, d) = (Vec2::ZERO, Vec2::new(4.0, 0.0), Vec2::new(6.0, 3.0), Vec2::new(1.0, 4.0));
        assert_eq!(reversed_loop(&[a, b, c, d]), [a, d, c, b]);
        // A kink at the seam stays first, a repeated closing point last.
        assert_eq!(reversed_loop(&[a, a, b, c, d]), [a, a, d, c, b]);
        assert_eq!(reversed_loop(&[a, b, c, d, a]), [a, d, c, b, a]);
        assert_eq!(reversed_loop(&[a, a]), [a, a]);
        assert!(reversed_loop(&[]).is_empty());
    }

    #[test]
    fn periodic_spline_clamps_to_the_same_curve() {
        let fit = [Vec2::new(0.0, 0.0), Vec2::new(4.0, 1.0), Vec2::new(5.0, 4.0), Vec2::new(1.0, 5.0)];
        // Uniform parameters: the control points wrap round (a chord-length fit is clamped).
        let p = Spline::fit_with(&fit, true, crate::FitOptions { knots: crate::KnotParam::Uniform, ..Default::default() });
        assert!(p.wraps() && p.is_periodic());
        let c = p.clamped().unwrap();
        assert!(!c.wraps() && c.is_periodic(), "the same smooth closed curve");
        let ((plo, phi), (clo, chi)) = (p.domain(), c.domain());
        for i in 0..=20 {
            let f = f64::from(i) / 20.0;
            assert!(p.eval(plo + (phi - plo) * f).near(c.eval(clo + (chi - clo) * f), 1e-9));
        }
        assert!(c.control.first().unwrap().near(p.eval(plo), 1e-9));
    }

    #[test]
    fn elevation_keeps_the_curve() {
        let s = cubic();
        let e = s.elevated(5).unwrap();
        assert_eq!(e.degree, 5);
        for i in 0..=20 {
            let t = f64::from(i) / 20.0;
            assert!(e.eval(t).near(s.eval(t), 1e-9), "{t}");
        }
        // A rational quarter circle elevated to a cubic stays on the circle.
        let q = Spline::from_conic_arc(Vec2::ZERO, Vec2::X * 2.0, Vec2::Y * 2.0, 0.0, 3.0).unwrap();
        let q3 = q.elevated(3).unwrap();
        let (lo, hi) = q3.domain();
        for i in 0..=20 {
            assert!((q3.eval(lo + (hi - lo) * f64::from(i) / 20.0).len() - 2.0).abs() < 1e-9);
        }
        assert!(s.elevated(2).is_none() && s.elevated(1000).is_none());
    }

    #[test]
    #[expect(clippy::many_single_char_names, reason = "The ellipse equation check keeps conventional center/axis/point notation.")]
    fn conic_arcs_are_exact() {
        let e = Ellipse { center: Vec2::new(1.0, 2.0), major: Vec2::new(4.0, 3.0), ratio: 0.5, start: 0.3, end: 5.5 };
        let s = Spline::from_ellipse(&e).unwrap();
        let (lo, hi) = s.domain();
        assert!(s.eval(lo).near(e.at_param(e.start), 1e-9) && s.eval(hi).near(e.at_param(e.end), 1e-9));
        // Every point satisfies the ellipse equation.
        let (a, b) = (e.major.len(), e.major.len() * e.ratio);
        let ux = e.major.normalized();
        for i in 0..=40 {
            let p = s.eval(lo + (hi - lo) * f64::from(i) / 40.0) - e.center;
            let (x, y) = (p.dot(ux), p.dot(ux.perp()));
            assert!(((x / a).powi(2) + (y / b).powi(2) - 1.0).abs() < 1e-9);
        }
        // Clockwise arcs run the other way.
        let cw = Spline::from_conic_arc(Vec2::ZERO, Vec2::X, Vec2::Y, 0.0, -1.0).unwrap();
        assert!(cw.eval(cw.domain().1).near(Vec2::new(1f64.cos(), -(1f64.sin())), 1e-12));
        assert!(Spline::from_conic_arc(Vec2::ZERO, Vec2::X, Vec2::X, 0.0, 1.0).is_none());
        assert!(Spline::from_conic_arc(Vec2::ZERO, Vec2::X, Vec2::Y, 0.0, f64::NAN).is_none());
    }

    #[test]
    fn join_line_arc_and_spline() {
        let line = Spline::from_line(Vec2::new(-5.0, 0.0), Vec2::ZERO, 1);
        let s = cubic();
        let j = line.joined(&s).unwrap();
        assert_eq!(j.degree, 3);
        let (lo, hi) = j.domain();
        assert!(j.eval(lo).near(Vec2::new(-5.0, 0.0), 1e-12) && j.eval(hi).near(Vec2::new(12.0, 2.0), 1e-12));
        // The line part is straight (parameter = distance), the spline part unchanged.
        for i in 0..=10 {
            assert!(j.eval(lo + 0.5 * f64::from(i)).near(Vec2::new(-5.0 + 0.5 * f64::from(i), 0.0), 1e-12));
            let f = f64::from(i) / 10.0;
            assert!(j.eval(5.0 + (hi - 5.0) * f).near(s.eval(f), 1e-9));
        }
        assert!((j.length() - (5.0 + s.length())).abs() < 1e-6);
        // A rational arc joined to a non-rational line.
        let arc = Spline::from_conic_arc(Vec2::new(12.0, 5.0), Vec2::new(0.0, -3.0), Vec2::new(3.0, 0.0), 0.0, 1.0).unwrap();
        let k = j.joined(&arc).unwrap();
        assert!(k.is_rational());
        assert!(k.eval(k.domain().1).near(arc.eval(arc.domain().1), 1e-9));
    }

    #[test]
    fn extension_runs_on_along_the_tangent() {
        let s = cubic();
        let (lo, hi) = s.domain();
        let t_end = s.unit_tangent(hi);
        let e = s.extended(true, 3.0).unwrap();
        assert!(e.eval(e.domain().1).near(s.eval(hi) + t_end * 3.0, 1e-9));
        assert!((e.length() - s.length() - 3.0).abs() < 1e-6);
        let b = s.extended(false, 2.0).unwrap();
        assert!(b.eval(b.domain().0).near(s.eval(lo) - s.unit_tangent(lo) * 2.0, 1e-9));
        assert!(s.extended(true, -1.0).is_none() && s.extended(true, f64::NAN).is_none());
    }

    #[test]
    fn spline_arc_length_and_inverse() {
        let l = Spline::from_line(Vec2::ZERO, Vec2::new(3.0, 4.0), 3);
        assert!((l.length() - 5.0).abs() < 1e-12);
        let q = Spline::from_conic_arc(Vec2::ZERO, Vec2::X * 2.0, Vec2::Y * 2.0, 0.0, std::f64::consts::PI).unwrap();
        assert!((q.length() - 2.0 * std::f64::consts::PI).abs() < 1e-6);
        let (lo, hi) = q.domain();
        let t = q.param_at_length(lo, std::f64::consts::PI).unwrap();
        assert!(q.eval(t).near(Vec2::new(0.0, 2.0), 1e-6));
        let t = q.param_at_length(hi, -std::f64::consts::PI / 2.0).unwrap();
        assert!(q.eval(t).near(Vec2::new(-2f64.sqrt(), 2f64.sqrt()), 1e-6));
        assert_eq!(q.param_at_length(lo, 1e9), Some(hi));
    }

    #[test]
    fn checked_length_tells_an_overflow_from_a_zero_length() {
        let l = Spline::from_line(Vec2::ZERO, Vec2::new(3.0, 4.0), 3);
        assert_eq!(l.checked_length(), Some(l.length()));
        let dot = Spline::from_line(Vec2::new(1.0, 1.0), Vec2::new(1.0, 1.0), 1);
        assert_eq!((dot.length(), dot.checked_length()), (0.0, Some(0.0)));
        // Finite ends 2e308 apart: over a knot span of 4 the speed is in f64's range and the length
        // past it; over a span of 1 the speed is past it too. `length` reads both as 0.
        let ends = vec![Vec2::new(-1e308, 0.0), Vec2::new(1e308, 0.0)];
        for span in [4.0, 1.0] {
            let huge = Spline { degree: 1, knots: vec![0.0, 0.0, span, span], control: ends.clone(), ..Spline::default() };
            assert_eq!((huge.length(), huge.checked_length()), (0.0, None), "{span}");
        }
        let mut invalid = l.clone();
        invalid.knots.reverse();
        assert_eq!(invalid.checked_length(), Some(0.0));
    }

    #[test]
    fn converged_length_counts_a_quadratic_turn_before_the_first_sample() {
        // y = 2t - 200t² reaches 0.005 at t = 1/200. Both Gauss rules can
        // miss that excursion and agree on the endpoint distance instead.
        let mut curve = Spline::from_control(vec![Vec2::ZERO, Vec2::Y, Vec2::new(0.0, -198.0)], 2);
        for _ in 0..2 {
            assert!((curve.converged_length().unwrap() - 198.01).abs() < 1e-9);
            curve.control.reverse();
        }
    }

    #[test]
    fn a_turn_next_to_a_panel_boundary_still_has_a_length() {
        // The turning point lies just two representable steps past 1/4.
        let turn = 0.25 + f64::EPSILON / 2.0;
        let curve = Spline::from_control(vec![Vec2::ZERO, Vec2::new(turn, 0.0), Vec2::new(2.0 * turn - 1.0, 0.0)], 2);
        let expected = turn * turn + (1.0 - turn) * (1.0 - turn);
        assert!((curve.converged_length().unwrap() - expected).abs() < 1e-12);
    }

    #[test]
    fn shifted_knots_can_hide_a_turn_only_below_the_length_tolerance() {
        // x = 2t·u − u² turns at u = t. The return adds twice the
        // squared distance of t from the nearest panel boundary.
        let tiny = 2.0_f64.powi(-27);
        let larger = 2.0_f64.powi(-16);
        // The first two differ only by a knot shift. Larger returns need
        // both resolvable samples and a representable split.
        for (shift, gap, measurable) in [
            (0.0, tiny, true),
            (2.0_f64.powi(22), tiny, true),
            (-2.0_f64.powi(18), 1.3 * 2.0_f64.powi(-29), true),
            (2.0_f64.powi(33), larger, false),
            (2.0_f64.powi(38), larger, false),
            (2.0_f64.powi(36), 1.8 * 2.0_f64.powi(-11), false),
        ] {
            for turn in [0.25 + gap, 0.75 - gap] {
                let mut curve = Spline::from_control(vec![Vec2::ZERO, Vec2::new(turn, 0.0), Vec2::new(2.0 * turn - 1.0, 0.0)], 2);
                curve.knots = vec![shift, shift, shift, shift + 1.0, shift + 1.0, shift + 1.0];
                assert!(!curve.has_short_length_span());
                let length = curve.converged_length();
                if measurable {
                    let expected = turn * turn + (1.0 - turn) * (1.0 - turn);
                    assert!((length.unwrap() - expected).abs() < 1e-12);
                } else {
                    assert_eq!(length, None);
                }
            }
        }
    }

    #[test]
    fn spline_length_sees_a_return_outside_the_quadrature_samples() {
        // Degree elevation preserves x = 2t - 200t². For a middle weight w
        // the turn solves 198(w-1)t² + (198+2w)t - w = 0.
        let cubic = Spline::from_control([0.0, 2.0 / 3.0, -196.0 / 3.0, -198.0].map(|x| Vec2::new(x, 0.0)).to_vec(), 3);
        assert!((cubic.converged_length().unwrap() - 198.01).abs() < 1e-9);
        for weight in [0.2, 0.9, 1.1] {
            let mut curve = Spline::from_control(vec![Vec2::ZERO, Vec2::X, Vec2::new(-198.0, 0.0)], 2);
            curve.weights = vec![1.0, weight, 1.0];
            let slope = 198.0 + 2.0 * weight;
            let turn = 2.0 * weight / (slope + (slope * slope + 792.0 * (weight - 1.0) * weight).sqrt());
            let expected = 198.0 + 2.0 * curve.eval(turn).x;
            assert!((curve.converged_length().unwrap() - expected).abs() < 1e-9);
        }
    }

    #[test]
    fn spline_length_checks_between_two_nearby_reversals_in_both_directions() {
        // The derivative 3(t-a)(t-b) has the same sign at both ends.
        // On the return it integrates to -(b-a)³/2. Rotate by a 3:4 slope.
        let (a, b) = (0.496_f64, 0.504_f64);
        let last = 1.0 - 1.5 * (a + b) + 3.0 * a * b;
        let xs = [0.0, a * b, 2.0 * a * b - (a + b) / 2.0, last];
        let mut curve = Spline::from_control(xs.map(|x| Vec2::new(3.0 * x, 4.0 * x)).to_vec(), 3);
        let expected = 5.0 * (last + (b - a).powi(3));
        for _ in 0..2 {
            assert!((curve.converged_length().unwrap() - expected).abs() < 1e-10);
            curve.control.reverse();
        }
    }

    #[test]
    fn spline_length_keeps_a_monotone_cubic_with_stationary_points() {
        for xs in [[0.0, 1.0, 2.0, 3.0], [0.0, 0.0, 3.0, 3.0], [0.0, 3.0, 0.0, 3.0]] {
            let curve = Spline::from_control(xs.map(|x| Vec2::new(x, 0.0)).to_vec(), 3);
            assert!((curve.converged_length().unwrap() - 3.0).abs() < 1e-10);
        }
    }

    #[test]
    fn spline_length_preserves_an_arc_at_extreme_common_weight_scales() {
        for (size, weight) in [(1e-120, -1e-250), (1e120, 1e250)] {
            let mut curve = Spline::from_control(vec![Vec2::new(size, 0.0), Vec2::new(size, size), Vec2::new(0.0, size)], 2);
            curve.weights = vec![weight, weight * std::f64::consts::FRAC_1_SQRT_2, weight];
            assert!((curve.converged_length().unwrap() / size - FRAC_PI_2).abs() < 1e-10);
        }
    }

    #[test]
    fn spline_length_keeps_a_smooth_cubic_and_stops_at_the_split_limit() {
        // Speed 3((1-t)² + t²) integrates to 2.
        let arch = Spline::from_control(vec![Vec2::ZERO, Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::X], 3);
        assert!((arch.converged_length().unwrap() - 2.0).abs() < 1e-10);

        // Many connected copies of a cubic with a hidden turn. No partial sum.
        let mut curve = Spline { degree: 3, control: vec![Vec2::ZERO], knots: vec![0.0; 4], ..Spline::default() };
        for i in 0..10 {
            let start = -198.0 * f64::from(i);
            curve.control.extend([2.0 / 3.0, -196.0 / 3.0, -198.0].map(|x| Vec2::new(start + x, 0.0)));
            curve.knots.extend([f64::from(i + 1); 3]);
        }
        curve.knots.push(10.0);
        assert!(curve.is_valid());
        assert_eq!(curve.converged_length(), None);
    }

    #[test]
    fn spline_length_rejects_an_unresolved_endpoint_on_either_side_of_a_span() {
        let corner = Vec2::new(1.0, 1.0);
        let mut quadratic = Spline::from_control(vec![Vec2::ZERO, Vec2::X, corner], 2);
        quadratic.weights = vec![1.0, 1e9, 1e9];
        // The cubic's false estimate of 1.528 even fits the chord and polygon
        // bounds. Two chords through its midpoint already exceed 1.58.
        let mut cubic = Spline::from_control(vec![Vec2::ZERO, Vec2::new(0.1, 0.0), Vec2::new(1.0, 0.05), Vec2::new(1.05, 1.0)], 3);
        cubic.weights = vec![1.0, 1e12, 1e12, 1e12];
        let joined = Spline {
            degree: 2,
            control: vec![Vec2::new(-1.0, 0.0), Vec2::new(-0.5, 0.0), Vec2::ZERO, Vec2::X, corner],
            knots: vec![0.0, 0.0, 0.0, 0.25, 0.25, 1.0, 1.0, 1.0],
            weights: vec![1.0, 1.0, 1.0, 1e9, 1e9],
            ..Spline::default()
        };
        for mut curve in [quadratic, cubic, joined] {
            for _ in 0..2 {
                assert!(curve.is_valid());
                assert_eq!(curve.converged_length(), None);
                curve.control.reverse();
                curve.weights.reverse();
                curve.knots.reverse();
                for u in &mut curve.knots {
                    *u = 1.0 - *u;
                }
            }
        }
    }

    #[test]
    fn spline_length_keeps_resolved_rational_spans() {
        let mut curve = Spline::from_control(vec![Vec2::ZERO, Vec2::X, Vec2::new(1.0, 1.0)], 2);
        curve.weights = vec![1.0, 2.0, 2.0];
        assert!((curve.converged_length().unwrap() - 1.679_958_660_962_35).abs() < 1e-10);
        // Inserting an interior knot at t leaves this rational curve unchanged.
        let t = 0.125;
        curve.control = vec![Vec2::ZERO, Vec2::new(2.0 * t / (1.0 + t), 0.0), Vec2::new(1.0, t), Vec2::new(1.0, 1.0)];
        curve.knots = vec![0.0, 0.0, 0.0, t, 1.0, 1.0, 1.0];
        curve.weights = vec![1.0, 1.0 + t, 2.0, 2.0];
        assert!((curve.converged_length().unwrap() - 1.679_958_660_962_35).abs() < 1e-10);
        // Geometric weights reparameterize the arch by rt/(1-t+rt), preserving its length.
        let mut arch = Spline::from_control(vec![Vec2::ZERO, Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::X], 3);
        for r in [2.0, 8.0] {
            arch.weights = vec![1.0, r, r * r, r * r * r];
            assert!((arch.converged_length().unwrap() - 2.0).abs() < 1e-10);
        }
    }

    #[test]
    fn converged_length_allows_either_common_weight_sign() {
        let mut line = Spline::from_control(vec![Vec2::ZERO, Vec2::new(3.0, 4.0)], 1);
        line.weights = vec![-1.0, -2.0];
        assert!((line.converged_length().unwrap() - 5.0).abs() < 1e-9);
        for weights in [[-1.0, 2.0], [1.0, -2.0], [0.0, 2.0]] {
            line.weights = weights.to_vec();
            assert_eq!(line.converged_length(), None, "{weights:?}");
        }
    }

    #[test]
    fn a_finite_estimate_at_the_depth_limit_need_not_be_a_measurement() {
        let mut line = Spline::from_control(vec![Vec2::ZERO, Vec2::new(3.0, 4.0)], 1);
        line.weights = vec![1.0, 2.0];
        assert!((line.converged_length().unwrap() - 5.0).abs() < 1e-9);
        for weights in [[1.0, 1e8], [1e8, 1.0], [1.0, 1e20], [1e-310, 1e-310]] {
            line.weights = weights.to_vec();
            assert!(line.checked_length().is_some());
            assert_eq!(line.converged_length(), None, "{weights:?}");
        }
    }

    #[test]
    fn spline_arc_length_on_a_tight_bend() {
        // One Bezier span that turns sharply: four fixed Gauss panels come out 0.3% short, and
        // the inverse disagrees with the measure (#705). Reference by composite Simpson.
        let pts = [(2.164, -9.484), (8.964, -13.012), (-16.428, -1.276), (18.58, -18.08)];
        let s = Spline::from_control(pts.iter().map(|&(x, y)| Vec2::new(x, y)).collect(), 3);
        let (lo, hi) = s.domain();
        assert!((s.length() - 26.708_124_545_291_4).abs() < 1e-6, "{}", s.length());
        for frac in [0.25, 0.5, 0.9] {
            let want = s.length() * frac;
            let t = s.param_at_length(lo, want).unwrap();
            assert!((s.length_between(lo, t) - want).abs() < 1e-6, "{frac}: {}", s.length_between(lo, t));
            let t = s.param_at_length(hi, -want).unwrap();
            assert!((s.length_between(t, hi) - want).abs() < 1e-6, "{frac}: {}", s.length_between(t, hi));
        }
    }

    #[test]
    fn param_at_length_inverts_length_between() {
        let pts = [(0.0, 0.0), (3.0, 5.0), (7.0, -4.0), (10.0, 1.0)];
        let s = Spline::from_control(pts.iter().map(|&(x, y)| Vec2::new(x, y)).collect(), 3);
        let (lo, _) = s.domain();
        let total = s.length();
        for frac in [0.25, 0.5, 0.75] {
            let d = total * frac;
            let t = s.param_at_length(lo, d).unwrap();
            assert!((s.length_between(lo, t) - d).abs() < 1e-6 * total, "{frac}");
        }
    }

    #[test]
    fn param_at_length_is_none_when_the_speed_overflows() {
        let ends = vec![Vec2::new(-1e308, 0.0), Vec2::new(1e308, 0.0)];
        let huge = Spline { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], control: ends, ..Spline::default() };
        assert_eq!(huge.param_at_length(0.0, 1.0), None);
        assert_eq!(huge.param_at_length(1.0, -1.0), None);
    }

    #[test]
    fn spline_area_term() {
        let pi = std::f64::consts::PI;
        // A rational half circle of radius 2 closed by its diameter: half the disc.
        let q = Spline::from_conic_arc(Vec2::ZERO, Vec2::X * 2.0, Vec2::Y * 2.0, 0.0, pi).unwrap();
        let (lo, hi) = q.domain();
        assert!((q.area_term_between(lo, hi, q.eval(lo)) - 2.0 * pi).abs() < 1e-10);
        // Backwards is the same area turning the other way.
        assert!((q.area_term_between(hi, lo, q.eval(lo)) + 2.0 * pi).abs() < 1e-10);
        // The whole circle, seen from its centre or from a point on it.
        let c = Spline::from_conic_arc(Vec2::new(5.0, -1.0), Vec2::X * 2.0, Vec2::Y * 2.0, 0.0, TAU).unwrap();
        let (lo, hi) = c.domain();
        assert!((c.area_term_between(lo, hi, Vec2::new(5.0, -1.0)) - 4.0 * pi).abs() < 1e-10);
        assert!((c.area_term_between(lo, hi, c.eval(lo)) - 4.0 * pi).abs() < 1e-10);
        // A cubic and its chord, against a polygon through 200 000 points on it.
        let s = cubic();
        let (lo, hi) = s.domain();
        let pts: Vec<Vec2> = (0..=200_000).map(|i| s.eval(lo + (hi - lo) * i as f64 / 200_000.0)).collect();
        let want = crate::shoelace(&pts);
        let got = s.area_term_between(lo, hi, s.eval(lo));
        assert!((got - want).abs() < 1e-8 * want.abs().max(1.0), "{got} vs {want}");
        // Split anywhere, the parts add up.
        let m = lo + (hi - lo) * 0.37;
        let o = Vec2::new(-3.0, 7.0);
        assert!((s.area_term_between(lo, m, o) + s.area_term_between(m, hi, o) - s.area_term_between(lo, hi, o)).abs() < 1e-10);
        // Nothing to measure: zero, not NaN.
        assert_eq!(s.area_term_between(f64::NAN, hi, o), 0.0);
        assert_eq!(s.area_term_between(lo, hi, Vec2::new(f64::INFINITY, 0.0)), 0.0);
    }

    #[test]
    fn param_at_length_on_invalid_domain_does_not_panic() {
        // Reversed bounds (knots out of order) and a NaN bound both make the spline invalid; a
        // finite start must come back unchanged rather than reach `clamp` with bad bounds.
        let mut reversed = cubic();
        reversed.knots.reverse();
        assert!(!reversed.is_valid() && reversed.domain().0 > reversed.domain().1);
        let mut nan = cubic();
        nan.knots[nan.degree] = f64::NAN;
        assert!(!nan.is_valid() && nan.domain().0.is_nan());
        for s in [reversed, nan] {
            assert_eq!(s.param_at_length(0.5, 1.0), Some(0.5));
            assert_eq!(s.param_at_length(0.5, -1.0), Some(0.5));
        }
    }

    #[test]
    #[expect(clippy::many_single_char_names, reason = "The ellipse arc-length reference uses conventional a/b/h/t notation.")]
    fn ellipse_arc_length() {
        let c = Ellipse::full(Vec2::ZERO, Vec2::new(3.0, 0.0), 1.0);
        assert!((c.length() - TAU * 3.0).abs() < 1e-9);
        let e = Ellipse::full(Vec2::ZERO, Vec2::new(5.0, 0.0), 0.6);
        // Ramanujan's approximation is good to ~1e-5 relative here.
        let (a, b) = (5.0f64, 3.0f64);
        let h = ((a - b) / (a + b)).powi(2);
        let ram = std::f64::consts::PI * (a + b) * (1.0 + 3.0 * h / (10.0 + (4.0 - 3.0 * h).sqrt()));
        assert!((e.length() - ram).abs() < 1e-4);
        let t = e.param_at_length(0.0, e.length() / 4.0).unwrap();
        assert!((t - FRAC_PI_2).abs() < 1e-9);
        let t = e.param_at_length(0.0, -e.length() / 4.0).unwrap();
        assert!((t + FRAC_PI_2).abs() < 1e-9);
        assert!(e.param_at_length(0.0, e.length() * 2.0).is_none());
        assert!(e.param_at_length(f64::NAN, 1.0).is_none());
        // A 100:1 ellipse, against the arithmetic-geometric mean's 40.010983297227.
        let flat = Ellipse::full(Vec2::ZERO, Vec2::new(10.0, 0.0), 0.01);
        assert!((flat.length() - 40.010_983_297_227).abs() < 1e-9, "{}", flat.length());
    }
}
