//! A spline as cubic Béziers, for output formats with curves of their own.

use super::Spline;
use crate::Vec2;

/// Highest degree written as cubics; a higher one is left to the caller to sample.
const MAX_CUBIC_DEGREE: usize = 11;
/// Most times one knot span is halved to reach the tolerance.
const MAX_HALVINGS: u32 = 16;

/// A control point of a rational Bézier piece: the point and its weight, the point relative to
/// the spline's first control point so that far drawings keep their digits.
type Weighted = (Vec2, f64);

impl Spline {
    /// The curve as cubic Béziers, in order, each `[start, control, control, end]`. A
    /// non-rational spline of degree 2 or 3 gives exactly one per knot span; a rational one or a
    /// higher degree is approximated, every point of a cubic within `tol` of the spline at the
    /// same parameter. A piece that does not start where the one before it ends is a jump of the
    /// curve. `None` when there is no such form (a straight spline of degree 1, an invalid one,
    /// a weight that isn't positive, degree over 11) or it would take more than `max` pieces.
    pub fn cubics(&self, tol: f64, max: usize) -> Option<Vec<[Vec2; 4]>> {
        let p = self.degree;
        if !self.is_valid() || !(2..=MAX_CUBIC_DEGREE).contains(&p) || tol.is_nan() || tol <= 0.0 {
            return None;
        }
        if !self.control.iter().all(|c| c.is_finite()) || !self.knots.iter().all(|k| k.is_finite()) {
            return None;
        }
        let weight = |i: usize| self.weights.get(i).copied().unwrap_or(1.0);
        if !(0..self.control.len()).map(weight).all(|w| w.is_finite() && w > 0.0) {
            return None;
        }
        let exact = p <= 3 && (0..self.control.len()).all(|i| weight(i) == weight(0));
        let origin = *self.control.first()?;
        let mut out = Vec::new();
        for (j, a, b) in self.indexed_knot_spans() {
            let piece = self.bezier_span(j, a, b, origin)?;
            if exact {
                out.push(elevated(&piece)?);
            } else {
                approximate(&piece, tol, max, MAX_HALVINGS, &mut out)?;
            }
            if out.len() > max {
                return None;
            }
        }
        if out.is_empty() {
            return None;
        }
        for cubic in &mut out {
            for q in cubic.iter_mut() {
                *q += origin;
                if !q.is_finite() {
                    return None;
                }
            }
        }
        Some(out)
    }

    /// The Bézier control points of knot span `j` (from `a` to `b`): the spline's blossom at
    /// `a` repeated `degree - i` times and `b` repeated `i` times.
    fn bezier_span(&self, j: usize, a: f64, b: f64, origin: Vec2) -> Option<Vec<Weighted>> {
        let p = self.degree;
        let mut base = Vec::with_capacity(p + 1);
        for i in j..=j + p {
            let w = self.weights.get(i).copied().unwrap_or(1.0);
            base.push(((*self.control.get(i)? - origin) * w, w));
        }
        // The knots that shape the span, `knots[j + 1..=j + 2 * p]`.
        let knots = self.knots.get(j + 1..=j + 2 * p)?;
        let mut out = Vec::with_capacity(p + 1);
        for i in 0..=p {
            let mut d = base.clone();
            for r in 1..=p {
                let t = if r <= p - i { a } else { b };
                for k in (r..=p).rev() {
                    let (low, high) = (*knots.get(k - 1)?, *knots.get(k + p - r)?);
                    let alpha = (t - low) / (high - low);
                    let (q, w) = *d.get(k - 1)?;
                    let at = d.get_mut(k)?;
                    *at = (q.lerp(at.0, alpha), w + (at.1 - w) * alpha);
                }
            }
            let (q, w) = *d.get(p)?;
            out.push((q / w, w));
        }
        Some(out)
    }
}

/// A polynomial Bézier of degree 2 or 3 as a cubic.
fn elevated(piece: &[Weighted]) -> Option<[Vec2; 4]> {
    match piece {
        [a, b, c] => Some([a.0, a.0.lerp(b.0, 2.0 / 3.0), c.0.lerp(b.0, 2.0 / 3.0), c.0]),
        [a, b, c, d] => Some([a.0, b.0, c.0, d.0]),
        _ => None,
    }
}

/// `n` choose `k`, for the small degrees used here.
fn choose(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |acc, i| acc * (n - i) as f64 / (i + 1) as f64)
}

/// Add cubics within `tol` of the rational Bézier `piece` (weights all positive): the cubic with
/// its end points and end derivatives, halving the piece while that one is too far off.
///
/// With `R = N / W` the piece and `Q` the cubic, `R - Q = (N - W Q) / W`. The numerator is a
/// polynomial of degree `p + 3` whose Bernstein coefficients are
/// `sum C(p, i) C(3, k - i) / C(p + 3, k) * w_i (P_i - Q_{k-i})`, so it stays inside their
/// largest length, and `W` is at least the smallest weight: a bound on the distance at every
/// parameter, not just at sampled ones.
fn approximate(piece: &[Weighted], tol: f64, max: usize, halvings: u32, out: &mut Vec<[Vec2; 4]>) -> Option<()> {
    let p = piece.len().checked_sub(1)?;
    let (first, last) = (*piece.first()?, *piece.last()?);
    let (second, before) = (*piece.get(1)?, *piece.get(p.checked_sub(1)?)?);
    let third = p as f64 / 3.0;
    let cubic =
        [first.0, first.0 + (second.0 - first.0) * (third * second.1 / first.1), last.0 + (before.0 - last.0) * (third * before.1 / last.1), last.0];
    let least = piece.iter().map(|q| q.1).fold(f64::INFINITY, f64::min);
    let mut off: f64 = 0.0;
    for k in 0..=p + 3 {
        let mut sum = Vec2::ZERO;
        for (j, q) in cubic.iter().enumerate() {
            let Some(i) = k.checked_sub(j).filter(|i| *i <= p) else { continue };
            let (point, w) = *piece.get(i)?;
            sum += (point - *q) * (w * choose(p, i) * choose(3, j) / choose(p + 3, k));
        }
        off = off.max(sum.len() / least);
    }
    if off <= tol {
        out.push(cubic);
        return (out.len() <= max).then_some(());
    }
    // Halve by de Casteljau, in homogeneous coordinates.
    let halvings = halvings.checked_sub(1)?;
    let mut rows: Vec<(Vec2, f64)> = piece.iter().map(|(q, w)| (*q * *w, *w)).collect();
    let mut left = Vec::with_capacity(p + 1);
    let mut right = Vec::with_capacity(p + 1);
    while let (Some(a), Some(b)) = (rows.first().copied(), rows.last().copied()) {
        left.push((a.0 / a.1, a.1));
        right.push((b.0 / b.1, b.1));
        rows = rows.windows(2).filter_map(|w| w.first().zip(w.get(1)).map(|(a, b)| (a.0.mid(b.0), (a.1 + b.1) / 2.0))).collect();
    }
    right.reverse();
    approximate(&left, tol, max, halvings, out)?;
    approximate(&right, tol, max, halvings, out)
}
