//! A parallel curve of a spline, as a spline through as few fit points as its shape needs.

use super::Spline;
use crate::spline_fit::{FitOptions, MAX_INTERP_POINTS};
use crate::{EPS, Vec2};

/// Most fit points a short spline's parallel curve gets; a longer one gets up to
/// [`POINTS_PER_KNOT`] for each knot, at most [`MAX_POINTS`], so that a long spline is not left
/// with too few and a preview of its offset stays quick.
const MIN_POINTS: usize = 400;
const POINTS_PER_KNOT: usize = 8;
const MAX_POINTS: usize = 4000;

/// How often fit points are added.
const MAX_ROUNDS: usize = 8;

/// The most a span turns (in radians, roughly) once fit points are added. A fit can pass close to
/// a sharper bend by its symmetry alone, and no longer does when only its neighbour is split.
const MAX_TURN: f64 = 0.8;

/// Where the fit is compared with the parallel curve between two fit points.
const SAMPLES: u32 = 8;

/// The sine of the turn at a knot that makes it a corner.
const CORNER: f64 = 1e-3;

impl Spline {
    /// The curve `d` to the left of this one (to the right when negative), within `tol`: a cubic
    /// through points of the exact parallel curve. It starts with one point at each knot of this
    /// spline (at each fit point, when it has them) and adds more only where the fit is off by
    /// more than `tol`. If refinement reaches its point or round limit, it can return a fit
    /// outside `tol` whose sampled errors are all smaller than `d.abs()`.
    ///
    /// Where a chain of Béziers ([`Spline::is_bezier_chain`], an imported SVG path) turns at a
    /// join (the direction changes by more than a rounding error, as when the file's numbers are
    /// rounded) it is cut there and each piece is fitted with half the tolerance as its target,
    /// subject to the same refinement limits. The copies are joined where their ends are no more
    /// than `tol` apart. A turn that leaves a wider gap is a corner, and so, on any other spline,
    /// is every turn at an inner knot. For a closed chain cut at its joins the same gap limit
    /// applies at the seam. If the seam of a closed spline is its only turn, the copy is fitted
    /// closed through the midpoint of the two offsets there.
    ///
    /// `None` where no smooth spline follows the parallel curve: this one has a corner or stops,
    /// or bends more sharply than `d` on that side, so that the parallel curve turns back. Also with more knots than a fit takes points.
    pub fn offset(&self, d: f64, tol: f64) -> Option<Spline> {
        let (lo, hi) = self.domain();
        if !(self.is_valid() && hi > lo && (hi - lo).is_finite() && d.is_finite() && tol > 0.0 && tol.is_finite()) {
            return None;
        }
        if !self.is_bezier_chain() {
            return self.offset_smooth(d, tol);
        }
        let ts = self.span_knots(lo, hi)?;
        let inner = ts.get(1..ts.len() - 1).unwrap_or(&[]);
        let cuts: Vec<f64> = inner.iter().copied().filter(|t| self.turns(t - EPS * (hi - lo), *t)).collect();
        if cuts.is_empty() {
            return self.offset_smooth(d, tol);
        }
        let bounds: Vec<f64> = std::iter::once(lo).chain(cuts).chain(std::iter::once(hi)).collect();
        let mut copy: Option<Spline> = None;
        for w in bounds.windows(2) {
            let piece = self.sub_between(w[0], w[1])?.offset_smooth(d, tol / 2.0)?;
            copy = Some(match copy {
                None => piece,
                Some(done) => {
                    if done.control.last()?.dist(*piece.control.first()?) > tol {
                        return None;
                    }
                    done.joined(&piece)?
                }
            });
        }
        let mut copy = copy?;
        if self.closed {
            // The ends of the copy meet at the midpoint between them, as at any other join.
            let (first, last) = (*copy.control.first()?, *copy.control.last()?);
            if first.dist(last) > tol {
                return None;
            }
            let mid = first.mid(last);
            *copy.control.first_mut()? = mid;
            *copy.control.last_mut()? = mid;
            copy.closed = true;
        }
        copy.is_valid().then_some(copy)
    }

    /// The knots inside the domain, without near repeats, ending with `hi`; `None` when there are
    /// fewer than two or more than a fit takes points.
    fn span_knots(&self, lo: f64, hi: f64) -> Option<Vec<f64>> {
        let mut ts: Vec<f64> = self.knots.iter().copied().filter(|t| (lo..=hi).contains(t)).collect();
        ts.dedup_by(|b, a| *b - *a <= EPS * (hi - lo));
        // The last one kept may be a near repeat of the end.
        *ts.last_mut()? = hi;
        (ts.len() >= 2 && ts.len() <= MAX_INTERP_POINTS).then_some(ts)
    }

    /// Whether the direction at `b` is not that at `a`: it has jumped, rather than rounding error.
    fn turns(&self, a: f64, b: f64) -> bool {
        let [a, b] = [a, b].map(|t| self.derivative_unchecked(t).normalized());
        a.dot(b) < 0.0 || a.cross(b).abs() > CORNER
    }

    /// [`Spline::offset`] of a spline with no turns at its inner knots.
    fn offset_smooth(&self, d: f64, tol: f64) -> Option<Spline> {
        let (lo, hi) = self.domain();
        if !(self.is_valid() && hi > lo && (hi - lo).is_finite() && d.is_finite() && tol > 0.0 && tol.is_finite()) {
            return None;
        }
        // The point at `t` and the direction there.
        let at = |t: f64| {
            let v = self.derivative_unchecked(t).normalized();
            let p = self.eval_valid(t, lo, hi) + v.perp() * d;
            (v != Vec2::ZERO && p.is_finite()).then_some((p, v))
        };
        let mut ts = self.span_knots(lo, hi)?;
        let inner = ts.get(1..ts.len() - 1).unwrap_or(&[]);
        if inner.iter().any(|t| self.turns(t - EPS * (hi - lo), *t)) {
            return None;
        }
        // Fit a closed curve through the seam point itself so later refits use the same shape.
        let seam = if self.closed && self.turns(hi, lo) {
            let (first, last) = (at(lo)?.0, at(hi)?.0);
            if first.dist(last) > tol {
                return None;
            }
            Some(first.mid(last))
        } else {
            None
        };
        // Too few points to give a shape: an open curve starts with three, a closed one with four.
        while ts.len() < if self.closed { 5 } else { 3 } {
            ts = halved(&ts, |_| true);
        }
        // Without an end tangent a fit-point spline is straight at that end, and so is its
        // parallel curve; any other end is held by its tangent.
        let straight = !self.closed && !self.fit.is_empty();
        let tangent = |own: Option<Vec2>, t: f64| (own.is_some() || !straight).then(|| self.derivative_unchecked(t).normalized());
        let opts = if seam.is_some() {
            // Take the seam tangent from the closed fit, which uses both sides of the turn.
            FitOptions::default()
        } else {
            FitOptions {
                start_tangent: tangent(self.fit_opts.start_tangent, lo),
                end_tangent: tangent(self.fit_opts.end_tangent, hi),
                ..FitOptions::default()
            }
        };
        let most = (ts.len() * POINTS_PER_KNOT).clamp(MIN_POINTS, MAX_POINTS);
        for round in 1..=MAX_ROUNDS {
            let mut pts: Vec<Vec2> = ts.iter().map(|t| Some(at(*t)?.0)).collect::<Option<_>>()?;
            if let Some(mid) = seam {
                *pts.first_mut()? = mid;
                *pts.last_mut()? = mid;
            }
            let chords: Vec<f64> = pts.windows(2).map(|w| w[0].dist(w[1])).collect();
            if self.closed {
                pts.pop();
            }
            let fit = Spline::fit_with_end_derivatives(&pts, self.closed, opts);
            if !fit.is_valid() {
                return None;
            }
            // The fit points are at the running chord length.
            let (fit_lo, fit_hi) = fit.domain();
            let scale = (fit_hi - fit_lo) / chords.iter().sum::<f64>();
            let mut start = fit_lo;
            let mut off = Vec::with_capacity(chords.len());
            for (w, chord) in ts.windows(2).zip(&chords) {
                let (mut worst, mut turn, mut last) = (0.0_f64, 0.0, at(w[0])?);
                for k in 1..SAMPLES {
                    let k = f64::from(k) / f64::from(SAMPLES);
                    let t = w[0] + (w[1] - w[0]) * k;
                    let (p, v) = at(t)?;
                    if (p - last.0).dot(v) < 0.0 {
                        return None;
                    }
                    turn += v.cross(last.1).abs();
                    last = (p, v);
                    // Newton steps to where the fit passes closest to that point.
                    let mut u = start + chord * scale * k;
                    for _ in 0..3 {
                        let v = fit.derivative_unchecked(u);
                        u = (u + (p - fit.eval_valid(u, fit_lo, fit_hi)).dot(v) / v.dot(v)).clamp(fit_lo, fit_hi);
                    }
                    let e = p.dist(fit.eval_valid(u, fit_lo, fit_hi));
                    worst = if e.is_finite() { worst.max(e) } else { f64::INFINITY };
                }
                off.push((worst, turn));
                start += chord * scale;
            }
            let done = off.iter().all(|(e, _)| *e <= tol);
            let next = halved(&ts, |i| off.get(i).is_some_and(|(e, turn)| *e > tol || *turn > MAX_TURN));
            if done || next.len() > most || round == MAX_ROUNDS {
                // Off by the distance itself even so: this is not that curve.
                return (done || off.iter().all(|(e, _)| *e < d.abs())).then_some(fit);
            }
            ts = next;
        }
        None
    }
}

/// `ts` with a value added halfway through each gap that `split` picks by its index.
fn halved(ts: &[f64], split: impl Fn(usize) -> bool) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::with_capacity(ts.len() * 2);
    for (i, w) in ts.windows(2).enumerate() {
        out.push(w[0]);
        if split(i) {
            out.push(f64::midpoint(w[0], w[1]));
        }
    }
    out.extend(ts.last());
    out
}
