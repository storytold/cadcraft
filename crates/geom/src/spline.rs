mod cubics;
mod offset;

use serde::{Deserialize, Serialize};

use crate::spline_fit::FitOptions;
use crate::{Bounds2, Vec2};

/// Largest B-spline degree treated as valid. Basis evaluation is O(degree²) per sample and
/// tessellation takes O(degree) samples, so an unbounded degree (DXF/HATCH can declare up to
/// 100 000) turns a tiny spline into billions of iterations (CWE-407). Real splines are low
/// degree (`AutoCAD` caps at 11); above this a spline evaluates to its control polygon instead.
pub const MAX_DEGREE: usize = 64;

/// A (possibly rational) B-spline curve, DXF SPLINE style.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Spline {
    pub degree: usize,
    pub knots: Vec<f64>,
    pub control: Vec<Vec2>,
    /// Empty = non-rational (all weights 1).
    #[serde(default)]
    pub weights: Vec<f64>,
    #[serde(default)]
    pub fit: Vec<Vec2>,
    #[serde(default)]
    pub closed: bool,
    /// How the curve was built from `fit` (knot parametrisation, end tangents, fit tolerance), so
    /// edits to the fit points rebuild it the same way.
    #[serde(default)]
    pub fit_opts: FitOptions,
}

impl Spline {
    /// A clamped uniform spline over control points.
    pub fn from_control(control: Vec<Vec2>, degree: usize) -> Spline {
        let n = control.len();
        let degree = degree.clamp(1, n.saturating_sub(1).max(1));
        let knots = clamped_uniform_knots(n, degree);
        Spline { degree, knots, control, weights: Vec::new(), fit: Vec::new(), closed: false, fit_opts: FitOptions::default() }
    }

    /// Cubic interpolation through fit points (chord-length parametrisation, natural-ish ends
    /// via a clamped knot vector: solve the banded system for control points).
    pub fn from_fit_points(fit: &[Vec2]) -> Spline {
        Spline::fit_with(fit, false, FitOptions::default())
    }

    /// Smooth closed cubic interpolation through fit points, as AutoCAD 2024 builds it: through
    /// the fit points and back to the first, with chord-length parameters, clamped, and with the
    /// same first derivative at both ends (see `Spline::fit_with`). A repeated closing fit point
    /// is dropped.
    pub fn from_fit_points_closed(fit: &[Vec2]) -> Spline {
        Spline::fit_with(fit, true, FitOptions::default())
    }

    /// Interpolation through fit points, open or closed (see `from_fit_points_closed`).
    pub fn from_fit(fit: &[Vec2], closed: bool) -> Spline {
        Spline::fit_with(fit, closed, FitOptions::default())
    }

    /// Closed and smooth where it closes: AutoCAD's "periodic" (DXF group 70 bit 2), which
    /// AutoCAD 2024 sets from the curve itself. Either the control points wrap round
    /// ([`Spline::wraps`]), or the knots are clamped and the curve has the same first derivative
    /// at both ends, as in AutoCAD's closed fit-point spline. The same direction with another
    /// length is not enough: AutoCAD clears the bit then too.
    pub fn is_periodic(&self) -> bool {
        self.wraps() || (self.closed && self.is_valid() && self.closes_smoothly())
    }

    /// Closed with an unclamped knot vector: the first `degree` control points repeat at the end,
    /// so the control points wrap round the seam (the knot shape; see [`Spline::is_periodic`]
    /// for the curve's).
    pub fn wraps(&self) -> bool {
        self.closed && self.knots.first() != self.knots.get(self.degree)
    }

    /// A chain of cubic Béziers, each starting where the one before it ends, as the SVG importer
    /// builds it from a path: a valid cubic without weights or fit points, clamped at both ends,
    /// with at least one join and every join a knot exactly three times over. Knots count as
    /// equal within [`crate::EPS`] of the range, so a chain whose knots a file rescaled still is
    /// one. Closing a chain with a straight span (`Spline::joined`) keeps it one. A single
    /// Bézier, with no join, is not, and neither is a fit-point spline with kinks, whose pieces
    /// can have the same knots.
    pub fn is_bezier_chain(&self) -> bool {
        if !(self.degree == 3 && self.weights.is_empty() && self.fit.is_empty() && self.is_valid()) {
            return false;
        }
        let (lo, hi) = self.domain();
        if !(hi > lo && (hi - lo).is_finite()) {
            return false;
        }
        let tol = crate::EPS * (hi - lo);
        // The distinct knots, each with how often it appears.
        let mut runs: Vec<(f64, usize)> = Vec::new();
        for &k in &self.knots {
            match runs.last_mut() {
                Some((at, n)) if k - *at <= tol => *n += 1,
                _ => runs.push((k, 1)),
            }
        }
        let [(first, 4), inner @ .., (last, 4)] = runs.as_slice() else {
            return false;
        };
        (*first - lo).abs() <= tol && (*last - hi).abs() <= tol && !inner.is_empty() && inner.iter().all(|(_, n)| *n == 3)
    }

    /// The ends meet with the same first derivative (to 1e-9 of its length). The spline must be
    /// valid.
    fn closes_smoothly(&self) -> bool {
        let (lo, hi) = self.domain();
        let (d0, d1) = (self.derivative(lo), self.derivative(hi));
        let speed = d0.len().max(d1.len());
        speed > 0.0 && d0.near(d1, 1e-9 * speed) && self.eval(lo).near(self.eval(hi), 1e-9 * speed * (hi - lo))
    }

    /// The number of distinct control points: control points that wrap round repeat their first
    /// `degree` at the end, and a clamped closed spline repeats its first at the end. Only points
    /// that really repeat count: with wrapping knots but a different tail, every control point is
    /// its own, even when only the last repeats the first.
    pub fn distinct_controls(&self) -> usize {
        let n = self.control.len();
        let u = n.saturating_sub(self.degree);
        let tail_repeats = || u > 0 && self.control.iter().zip(self.control.iter().skip(u)).all(|(a, b)| a.near(*b, 1e-12));
        if self.wraps() && tail_repeats() {
            u
        } else if self.closed && !self.wraps() && n > 2 && self.control.first().zip(self.control.last()).is_some_and(|(a, b)| a.near(*b, 1e-12)) {
            n - 1
        } else {
            n
        }
    }

    /// Indices holding distinct control point `j` (with its repeats).
    pub fn control_copies(&self, j: usize) -> Vec<usize> {
        let (n, u) = (self.control.len(), self.distinct_controls());
        if j >= u {
            return Vec::new();
        }
        let mut out = vec![j];
        if u < n {
            out.extend((j + u..n).step_by(u.max(1)));
        }
        out
    }

    pub fn is_valid(&self) -> bool {
        let n = self.control.len();
        n > self.degree
            && self.degree >= 1
            && self.degree <= MAX_DEGREE
            && self.knots.len() == n + self.degree + 1
            && self.knots.windows(2).all(|w| w.first() <= w.get(1))
    }

    pub fn domain(&self) -> (f64, f64) {
        let lo = self.knots.get(self.degree).copied().unwrap_or(0.0);
        let hi = self.knots.get(self.control.len()).copied().unwrap_or(1.0);
        (lo, hi)
    }

    /// Evaluate at parameter `t` (de Boor via basis functions).
    pub fn eval(&self, t: f64) -> Vec2 {
        if !self.is_valid() {
            return self.control.first().copied().unwrap_or_default();
        }
        let (lo, hi) = self.domain();
        self.eval_valid(t, lo, hi)
    }

    /// `eval` on a spline `is_valid` has accepted, given its `domain()`, so sampling many points
    /// validates once (`is_valid` walks the knot vector).
    #[expect(clippy::many_single_char_names, reason = "De Boor evaluation keeps the standard p/w/b/k notation shared with basis_ref.")]
    pub(crate) fn eval_valid(&self, t: f64, lo: f64, hi: f64) -> Vec2 {
        let n = self.control.len().saturating_sub(1);
        let t = t.clamp(lo, hi);
        let span = find_span(n, self.degree, t, &self.knots);
        let (mut nb, mut left, mut right) = ([0.0; MAX_STACK_DEGREE + 1], [0.0; MAX_STACK_DEGREE + 1], [0.0; MAX_STACK_DEGREE + 1]);
        let heap;
        let b: &[f64] = if self.degree <= MAX_STACK_DEGREE {
            basis_into(span, t, self.degree, &self.knots, &mut nb, &mut left, &mut right);
            nb.get(..=self.degree).unwrap_or(&[])
        } else {
            heap = basis(span, t, self.degree, &self.knots);
            &heap
        };
        let mut p = Vec2::ZERO;
        let mut wsum = 0.0;
        for (k, nb) in b.iter().enumerate() {
            let idx = span + k - self.degree;
            let w = if self.weights.is_empty() { 1.0 } else { self.weights.get(idx).copied().unwrap_or(1.0) };
            if let Some(c) = self.control.get(idx) {
                p += *c * (nb * w);
                wsum += nb * w;
            }
        }
        if wsum.abs() > 1e-300 { p / wsum } else { p }
    }

    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Span and segment counts are capped at MAX_SAMPLES; shares are nonnegative fractions of it before conversion."
    )]
    pub fn tessellate(&self, tol: f64) -> Vec<Vec2> {
        if !self.is_valid() {
            return self.control.clone();
        }
        let tol = tol.max(1e-9);
        // With no span, or more spans than the cap has segments, the spline takes one grid over
        // its domain; that is settled before any span's bound is computed, as none would be used.
        let count = self.indexed_knot_spans().take(MAX_SAMPLES + 1).count();
        if count == 0 || count > MAX_SAMPLES {
            return self.samples(self.sample_count(tol).max(1)).collect();
        }
        // Each span with its control-polygon length and the segments it needs by itself.
        let spans = self.span_needs(tol);
        // A rational spline samples by its spans' bounds only when every span has one (each
        // weight it uses is positive, and the curve does not jump at an interior knot), none
        // asks for more than its count without a bound, and together they fit under the cap;
        // otherwise every span takes that count. The bound is loose where the weights are very
        // unequal: there it would take more points than needed, and past the cap, where the
        // needs share it, it would take segments from the other spans (#3872). So a rational
        // spline is either sampled by its bounds, with no more points than before, or sampled
        // exactly as before. By its bounds, each span is within the tolerance of its chords. A
        // non-rational span's need is its bound either way.
        let bounded = needs_hold(&spans);
        let spans: Vec<_> = spans
            .into_iter()
            .map(|(a, b, length, bound, unbounded)| (a, b, length, if bounded { bound.map_or(unbounded, |n| n.max(1)) } else { unbounded }))
            .collect();
        // The whole spline takes the segments its control polygon calls for (`sample_count`,
        // scale-free and with its floor), as it did before the spans were sampled one by one:
        // a floor for each span multiplies the count by the number of spans (#3920). Each span
        // gets what it needs first, so a short span that bends is not left to one chord, and
        // what is over is shared in proportion to the spans' control-polygon lengths (evenly
        // when no length is usable). When the needs alone pass the cap, each span keeps one
        // segment, for its ends and a corner at a repeated knot, and the rest of the cap is
        // shared in proportion to what the spans need beyond that one.
        let base = spans.len();
        let needed: usize = spans.iter().map(|s| s.3).sum();
        let total = self.sample_count(tol).max(needed).min(MAX_SAMPLES);
        let fits = needed <= total;
        let pool = total - if fits { needed } else { base };
        let lengths: f64 = spans.iter().map(|s| s.2).sum();
        let by_length = lengths.is_finite() && lengths > 0.0;
        let whole = if !fits {
            (needed - base) as f64
        } else if by_length {
            lengths
        } else {
            base as f64
        };
        let (lo, hi) = self.domain();
        let mut out = Vec::with_capacity(total + 1);
        let (mut acc, mut used) = (0.0, 0usize);
        for (a, b, length, need) in spans {
            // Rounded on the running total, so the shares add up to `pool`; the fraction first,
            // at most 1, so a huge length can't overflow.
            acc += if !fits {
                (need - 1) as f64
            } else if by_length {
                length
            } else {
                1.0
            };
            let upto = ((pool as f64 * (acc / whole).min(1.0)) as usize).min(pool);
            let seg = if fits { need } else { 1 } + upto.saturating_sub(used);
            used = used.max(upto);
            let divisor = u32::try_from(seg).map(f64::from).unwrap_or(1.0);
            out.push(self.eval_valid(a, lo, hi));
            let mut previous = a;
            for i in 1..seg {
                let step = u32::try_from(i).map(f64::from).unwrap_or(0.0);
                let t = a + (b - a) * step / divisor;
                if t > previous && t < b {
                    out.push(self.eval_valid(t, lo, hi));
                    previous = t;
                }
            }
        }
        out.push(self.eval_valid(hi, lo, hi));
        out
    }

    /// Whether [`Spline::tessellate`] at `tol` is sure to stay within `tol` of the curve. Not when
    /// it jumps from one piece to the next, when it has more knot spans than are sampled one by one, when its spans need more points than
    /// are taken, or when its weights leave no bound: then it can run far out between two points.
    pub fn tessellates_within(&self, tol: f64) -> bool {
        if !self.is_valid() || self.jumps() || !(1..=MAX_SAMPLES).contains(&self.indexed_knot_spans().take(MAX_SAMPLES + 1).count()) {
            return false;
        }
        let spans = self.span_needs(tol.max(1e-9));
        // A span that needs more than the cap says the cap (`sag_segments`).
        needs_hold(&spans) && spans.iter().filter_map(|s| s.3).sum::<usize>() < MAX_SAMPLES
    }

    /// Each knot span with its control-polygon length and the segments it needs by itself: a count
    /// that keeps it within the tolerance, when one is known, and the count it takes without one.
    fn span_needs(&self, tol: f64) -> Vec<SpanNeed> {
        // With every weight 1 (or none) the curve is the non-rational one.
        let polynomial = self.weights.iter().all(|w| *w == 1.0);
        // A span's bound covers the curve up to its end knot, but the span's last step is drawn to
        // the next span's first point, so at a jump the bound does not hold.
        let jumps = !polynomial && self.jumps();
        self.indexed_knot_spans()
            .map(|(j, a, b)| {
                let length: f64 = self
                    .control
                    .get(j..=j + self.degree)
                    .unwrap_or(&[])
                    .windows(2)
                    .filter_map(|w| w.first().zip(w.get(1)).map(|(a, b)| a.dist(*b)))
                    .sum();
                // A count that keeps the span within the tolerance, when one is known, and the
                // count the span takes without one.
                if polynomial {
                    let need = self.span_sag_segments(j, b - a, tol).unwrap_or_else(|| self.segments_for(length / tol)).max(1);
                    (a, b, length, Some(need), need)
                } else {
                    // With positive weights the span and its chord lie in the hull of its
                    // control points, which is no wider than their polygon is long, and its
                    // chord error is bounded (`rational_span_sag_segments`). A control point
                    // past the end of the weights has weight 1, as in `eval_valid`.
                    let positive = self.span_weights_positive(j);
                    let unbounded = if positive && length <= tol { 1 } else { self.segments_for(length / tol) }.max(1);
                    let bound = if !positive || jumps {
                        None
                    } else if length <= tol {
                        Some(1)
                    } else {
                        self.rational_span_sag_segments(j, a, b, tol)
                    };
                    (a, b, length, bound, unbounded)
                }
            })
            .collect()
    }

    /// How many segments a tessellation at `tol` takes: the control-polygon length guides it,
    /// capped at `MAX_SAMPLES`.
    fn sample_count(&self, tol: f64) -> usize {
        self.segments_for(self.polygon_length() / tol.max(1e-9))
    }

    /// The segments for a control polygon `ratio` times the tolerance: dimensionless, so a
    /// spline and its scaled copy sample alike at any scale.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "The floating count is clamped to 8..=2000 before its truncating conversion to usize."
    )]
    fn segments_for(&self, ratio: f64) -> usize {
        let n = (ratio.sqrt() * 2.0).clamp(8.0, 2000.0) as usize * self.degree.max(1);
        n.min(MAX_SAMPLES)
    }

    /// The fewest equal parameter steps that keep knot span `j` (as
    /// [`Spline::indexed_knot_spans`] numbers it, `width` wide in parameter) within `tol` of its
    /// chords, for a non-rational spline. A chord over a step `h` strays from the curve by at
    /// most `h² / 8` times the largest second derivative there, and on the span that is at most
    /// the largest of the second derivative's control points (its convex hull), from
    /// [`Spline::span_second_derivative_bound`]. At least one; `None` when the bound is not
    /// finite (huge or non-finite coordinates or knots).
    fn span_sag_segments(&self, j: usize, width: f64, tol: f64) -> Option<usize> {
        sag_segments(self.span_second_derivative_bound(j, width, |i| self.control.get(i).copied())?, tol)
    }

    /// [`Spline::span_sag_segments`] for a rational span (`a` to `b` in parameter) whose
    /// weights are all positive (#3872). Over the span `C = P[j] + A / w`, where `A` (control
    /// points `w[i] (P[i] - P[j])`) and `w` (the weights) are non-rational. On a step from `s`
    /// to `t`, interpolate `A` and `w` linearly between their values there as `LA` and `Lw`:
    /// `Q = P[j] + LA / Lw` is a point of the chord from `C(s)` to `C(t)`, and
    /// `C - Q = ((A - LA) - (Q - P[j]) (w - Lw)) / w`. Each interpolation error is at most
    /// `h² / 8` times the largest second derivative ([`Spline::span_second_derivative_bound`]),
    /// `Q` is no farther from `P[j]` than the farthest control point of the span (the chord
    /// lies in their hull), and `w` is at least [`Spline::span_least_weight`]. So the chord
    /// error is at most `h² / 8` times `(|A''| + far |w''|) / least`. A degree-1 span has no
    /// second derivative: it lies on its chord and needs one segment, whatever its weights.
    /// `None` when the bound is not finite.
    fn rational_span_sag_segments(&self, j: usize, a: f64, b: f64, tol: f64) -> Option<usize> {
        let weight = |i: usize| self.weights.get(i).copied().unwrap_or(1.0);
        let origin = *self.control.get(j)?;
        let mut far = 0.0_f64;
        for i in j..=j + self.degree {
            far = far.max(self.control.get(i)?.dist(origin));
        }
        let curve = self.span_second_derivative_bound(j, b - a, |i| Some((*self.control.get(i)? - origin) * weight(i)))?;
        let weights = self.span_second_derivative_bound(j, b - a, |i| Some(Vec2::new(weight(i), 0.0)))?;
        let least = self.span_least_weight(j, a, b, weights);
        if least.is_nan() || least <= 0.0 {
            return None;
        }
        sag_segments((curve + far * weights) / least, tol)
    }

    /// A lower bound for the weight function `w` on knot span `j` (`a` to `b`), whose second
    /// derivative there, in the span's own parameter, is at most `bend`: the larger of the
    /// span's least weight (the basis is a partition of unity there) and the least of `w` at
    /// nine even samples less `bend / (8 * 8²)`, what `w` can sag below the chord between two
    /// neighbouring samples. The samples lift the bound where a small weight is outweighed by
    /// its neighbours over the whole span.
    fn span_least_weight(&self, j: usize, a: f64, b: f64, bend: f64) -> f64 {
        const STEPS: u32 = 8;
        let p = self.degree;
        let weight = |i: usize| self.weights.get(i).copied().unwrap_or(1.0);
        let least = (j..=j + p).map(weight).fold(f64::INFINITY, f64::min);
        let sampled = (0..=STEPS)
            .map(|k| {
                let u = a + (b - a) * f64::from(k) / f64::from(STEPS);
                basis(j + p, u, p, &self.knots).iter().enumerate().map(|(i, n)| n * weight(j + i)).sum::<f64>()
            })
            // A NaN sample proves nothing, so it drops the samples' bound, which `min` would not.
            .fold(f64::INFINITY, |low, w| if w.is_nan() { f64::NEG_INFINITY } else { low.min(w) });
        least.max(sampled - bend / (8.0 * f64::from(STEPS * STEPS)))
    }

    /// The largest second derivative control point on knot span `j` (`width` wide in
    /// parameter) of the non-rational spline with this one's degree and knots whose control
    /// point `i` is `value(i)`, which bounds its second derivative there (its convex hull). The
    /// first derivative's control points are `p (V[i+1] - V[i]) / (u[i+p+1] - u[i+1])`, the
    /// second's the same of those with `p - 1` and `u[i+p+1] - u[i+2]`; each knot difference
    /// contains the span, so none is zero. Both are taken in the span's own parameter (0 to 1):
    /// the span's width over each knot difference is at most 1, where the bare differences of
    /// a huge knot vector would take the second derivative to zero and those of a tiny one to
    /// infinity. A NaN counts as unbounded; `None` when a control point or knot is missing.
    #[expect(clippy::cast_precision_loss, reason = "The degree is at most MAX_DEGREE.")]
    fn span_second_derivative_bound(&self, j: usize, width: f64, value: impl Fn(usize) -> Option<Vec2>) -> Option<f64> {
        let p = self.degree;
        let knot = |i: usize| self.knots.get(i).copied();
        let first = |i: usize| Some((value(i + 1)? - value(i)?) * (p as f64 * (width / (knot(i + p + 1)? - knot(i + 1)?))));
        let mut most = 0.0_f64;
        for i in j..(j + p).saturating_sub(1) {
            let second = ((first(i + 1)? - first(i)?) * ((p - 1) as f64 * (width / (knot(i + p + 1)? - knot(i + 2)?)))).len();
            // A NaN counts as unbounded, which `max` would drop.
            most = if second.is_nan() { f64::INFINITY } else { most.max(second) };
        }
        Some(most)
    }

    fn polygon_length(&self) -> f64 {
        self.control.windows(2).map(|w| w.first().zip(w.get(1)).map_or(0.0, |(a, b)| a.dist(*b))).sum()
    }

    /// `n + 1` points evenly spaced in parameter over the domain (the spline must be valid).
    #[expect(clippy::cast_precision_loss, reason = "Internal callers cap sample counts at MAX_SAMPLES (4000), so every index is exact as f64.")]
    fn samples(&self, n: usize) -> impl Iterator<Item = Vec2> + '_ {
        let (lo, hi) = self.domain();
        (0..=n).map(move |i| self.eval_valid(lo + (hi - lo) * i as f64 / n as f64, lo, hi))
    }

    /// The box round the curve, from as many samples as `tessellate` takes at a tolerance
    /// relative to the spline's own size (1e-3 of its control box's diagonal), spread over the
    /// knot spans in proportion to their length with at least eight per span (its ends included),
    /// so a narrow span, which one grid over the whole domain can step over entirely, is seen
    /// too. The box can fall short of an extreme by the sag between two samples: under 1e-3 of
    /// the spline's size where the budget sets the count, under 1% in a very narrow span held
    /// to the eight-segment floor, whatever the drawing's units (zoom extents and selection pre-filtering
    /// tolerate that; the sampled box was never exact). A fixed absolute tolerance sampled the
    /// 4000-point cap on every spline of a drawing in millimetres, a third of the time a large
    /// drawing took to open (#1076); a typical spline now takes a few hundred evaluations. The
    /// cap holds over all spans: the floor drops below eight per span when that would exceed it,
    /// and a spline with more spans than two each allow gets its control box, which contains the
    /// curve unless a weight is negative (then the grid). A degree-1 spline with positive weights
    /// is its control polygon, so its control box is exact; a degenerate spline gets its control
    /// box, which contains the curve (the box of the finite control points when one is not
    /// finite: `hull` skips it, but it would poison every sample).
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Budgets and per-span counts are capped at MAX_SAMPLES; span fractions are nonnegative before conversion."
    )]
    pub fn bounds(&self) -> Bounds2 {
        let hull = Bounds2::from_points(self.control.iter().copied());
        let diag = hull.min.dist(hull.max);
        let finite = self.control.iter().all(|c| c.is_finite()) && self.weights.iter().all(|w| w.is_finite());
        // The convex hull property, which makes the control box contain the curve and a
        // degree-1 spline its control polygon, needs every weight positive.
        let positive = self.weights.iter().all(|w| *w > 0.0);
        if !self.is_valid() || !finite {
            return hull;
        }
        // With a zero or negative weight even a degenerate control box is no bound (zero weights
        // evaluate to the origin), so only positive weights take these shortcuts.
        if positive && (self.degree == 1 || !(diag.is_finite() && diag > 0.0)) {
            return hull;
        }
        let spans = self.knot_spans().count();
        if spans == 0 {
            return hull;
        }
        if spans > MAX_SAMPLES / 2 {
            // Too many spans for two samples each: the control box contains the curve when no
            // weight is negative (the convex hull property), so it is the safe answer; a grid could
            // step over a narrow span. Negative weights void that property, so they keep the grid.
            if positive {
                return hull;
            }
            return Bounds2::from_points(self.samples(MAX_SAMPLES));
        }
        let (lo, hi) = self.domain();
        let floor = 8.min(MAX_SAMPLES / spans);
        // The span's share of the domain first: huge knots (1e308, from a hostile edit) would
        // overflow `budget * (b - a)` to infinity and the cast to a boundless count.
        let segments = |budget: usize, (a, b): (f64, f64)| floor.max((budget as f64 * ((b - a) / (hi - lo))) as usize).min(MAX_SAMPLES);
        let n = self.segments_for(self.polygon_length() / (diag * 1e-3));
        let budget = if self.knot_spans().map(|s| segments(n, s)).sum::<usize>() <= MAX_SAMPLES { n } else { MAX_SAMPLES - floor * spans };
        let mut out = Bounds2::EMPTY;
        for (a, b) in self.knot_spans() {
            let seg = segments(budget, (a, b));
            for i in 0..seg {
                out.add(self.eval_valid(a + (b - a) * i as f64 / seg as f64, lo, hi));
            }
        }
        out.add(self.eval_valid(hi, lo, hi));
        out
    }

    /// Points along the curve for measuring it (AREA). Each knot span has a segment, so a narrow
    /// span, which one grid over the whole domain can step over entirely, is measured too. The
    /// count [`Spline::tessellate`] takes at `tol` is then shared out among the spans that bend
    /// ([`Spline::span_bend`]), by the cube root of their bend: a span's chord error falls with
    /// the square of its segments, so that share keeps the total error least. A straight span
    /// keeps its one segment, which measures it exactly. The points number one per span plus
    /// that count, past `MAX_SAMPLES` when the spans are that many, as [`Spline::length`]
    /// integrates every span. An invalid spline gives its control points, as `tessellate` does.
    pub fn tessellate_spans(&self, tol: f64) -> Vec<Vec2> {
        if !self.is_valid() {
            return self.control.clone();
        }
        let (lo, hi) = self.domain();
        let n = self.sample_count(tol);
        let spans: Vec<(f64, f64, f64)> = self.indexed_knot_spans().map(|(j, a, b)| (a, b, self.span_bend(j).cbrt())).collect();
        if spans.is_empty() {
            return self.samples(n).collect();
        }
        let total: f64 = spans.iter().map(|s| s.2).sum();
        let shared = total.is_finite() && total > 0.0;
        let mut out = Vec::with_capacity(spans.len() + n + 1);
        let (mut acc, mut used) = (0.0, 0);
        for (a, b, share) in spans {
            // Rounded on the running total, so the extra samples add up to `n` however thinly the
            // shares are spread; the fraction first, at most 1, so a huge bend can't overflow.
            acc += share;
            let upto = if shared { (n as f64 * (acc / total).min(1.0)) as usize } else { 0 };
            let seg = 1 + upto.saturating_sub(used);
            used = used.max(upto);
            out.extend((0..seg).map(|i| self.eval_valid(a + (b - a) * i as f64 / seg as f64, lo, hi)));
        }
        out.push(self.eval_valid(hi, lo, hi));
        out
    }

    /// Whether every weight knot span `j` (as [`Spline::indexed_knot_spans`] numbers it) uses is
    /// positive, so the span lies in the convex hull of its control points. A control point
    /// past the end of the weights has weight 1, as in `eval_valid`: the weights are looked up
    /// one by one, since a range past the end finds none of them.
    fn span_weights_positive(&self, j: usize) -> bool {
        (j..=j + self.degree).all(|i| self.weights.get(i).is_none_or(|w| *w > 0.0))
    }

    /// How far knot span `j` (as [`Spline::indexed_knot_spans`] numbers it) can stray from its
    /// chord, as an area: twice the largest triangle its first control point, the one farthest
    /// from it and another make. That is between a quarter of the area of their convex hull and
    /// twice it. With positive weights the span and its chord lie in that hull, so the area
    /// between them is no more; it is zero when the points are collinear, and then the span is
    /// straight. A weight that isn't positive lets the span leave the hull, so the square of the
    /// points' polygon length counts instead.
    fn span_bend(&self, j: usize) -> f64 {
        let Some(pts) = self.control.get(j..=j + self.degree) else { return 0.0 };
        let Some(&a) = pts.first() else { return 0.0 };
        if !self.span_weights_positive(j) {
            let len: f64 = pts.windows(2).filter_map(|w| w.first().zip(w.get(1)).map(|(p, q)| p.dist(*q))).sum();
            return len * len;
        }
        let far = pts.iter().copied().max_by(|p, q| a.dist(*p).total_cmp(&a.dist(*q))).unwrap_or(a);
        pts.iter().map(|p| (*p - a).cross(far - a).abs()).fold(0.0, f64::max)
    }

    /// The non-empty knot spans the curve is defined over, in parameter order.
    pub(crate) fn knot_spans(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        self.indexed_knot_spans().map(|(_, a, b)| (a, b))
    }

    /// The non-empty knot spans with the index of the first of the `degree + 1` control points
    /// that shape each.
    pub(crate) fn indexed_knot_spans(&self) -> impl Iterator<Item = (usize, f64, f64)> + '_ {
        let knots = self.knots.get(self.degree..=self.control.len()).unwrap_or(&[]);
        knots.windows(2).enumerate().filter_map(|(j, w)| w.first().zip(w.get(1)).map(|(a, b)| (j, *a, *b)).filter(|(_, a, b)| b > a))
    }

    /// Whether a knot inside the domain repeats more than `degree` times, where the curve may
    /// jump from the end of one span to the start of the next.
    fn jumps(&self) -> bool {
        let (lo, hi) = self.domain();
        self.knots.chunk_by(|a, b| a == b).any(|run| run.len() > self.degree && run.first().is_some_and(|u| *u > lo && *u < hi))
    }
}

/// Most segments `tessellate` and `bounds` evaluate for one spline (#268: a high degree on many
/// control points took minutes).
const MAX_SAMPLES: usize = 4000;

/// A knot span: its ends, its control-polygon length, the segments that keep it within the
/// tolerance when known, and those it takes otherwise ([`Spline::span_needs`]).
type SpanNeed = (f64, f64, f64, Option<usize>, usize);

/// Whether every span has a count that keeps it within the tolerance, and they fit under the cap.
fn needs_hold(spans: &[SpanNeed]) -> bool {
    spans.iter().all(|s| s.3.is_some_and(|n| n <= s.4)) && spans.iter().filter_map(|s| s.3).sum::<usize>() <= MAX_SAMPLES
}

/// The fewest equal steps over a span's own parameter (0 to 1) that keep its chords within
/// `tol` of a curve whose second derivative there is at most `most`: a chord over a step `h`
/// strays by at most `h² / 8` times it. At least one, at most `MAX_SAMPLES`; `None` when the
/// count is not finite.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "The finite count is clamped to 1..=MAX_SAMPLES before its truncating conversion."
)]
fn sag_segments(most: f64, tol: f64) -> Option<usize> {
    let n = (most / (8.0 * tol)).sqrt().ceil();
    n.is_finite().then(|| n.clamp(1.0, MAX_SAMPLES as f64) as usize)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "Knot indices are sampled as normalized f64 parameters; any precision loss would only be beyond 2^53 allocated control points."
)]
pub(crate) fn clamped_uniform_knots(n: usize, degree: usize) -> Vec<f64> {
    let mut k = vec![0.0; degree + 1];
    let inner = n.saturating_sub(degree + 1);
    for i in 1..=inner {
        k.push(i as f64 / (inner + 1) as f64);
    }
    k.extend(std::iter::repeat_n(1.0, degree + 1));
    k
}

pub(crate) fn find_span(n: usize, p: usize, u: f64, knots: &[f64]) -> usize {
    let kn = knots.get(n + 1).copied().unwrap_or(1.0);
    if u >= kn {
        // Extra end knots leave empty spans whose basis functions all vanish. Evaluate the
        // endpoint from the last non-empty span, if the domain has one.
        if let Some(starts) = knots.get(p..=n)
            && starts.last() == Some(&kn)
            && let Some(i) = starts.partition_point(|&k| k < kn).checked_sub(1)
        {
            return p + i;
        }
        return n;
    }
    let mut low = p;
    let mut high = n + 1;
    let mut mid = usize::midpoint(low, high);
    let mut guard = 0;
    while guard < 200 {
        guard += 1;
        let km = knots.get(mid).copied().unwrap_or(0.0);
        let km1 = knots.get(mid + 1).copied().unwrap_or(1.0);
        if u < km {
            high = mid;
        } else if u >= km1 {
            low = mid;
        } else {
            break;
        }
        mid = usize::midpoint(low, high);
    }
    mid
}

/// Highest degree `eval` works out on the stack. The DXF reader and the SPLINE command cap the
/// degree at 10; degrees 11 up to `MAX_DEGREE` (a programmatic spline) take a heap buffer.
pub(crate) const MAX_STACK_DEGREE: usize = 10;

/// The `p + 1` non-zero basis functions of degree `p` at `u` in `span`.
pub(crate) fn basis(span: usize, u: f64, p: usize, knots: &[f64]) -> Vec<f64> {
    let mut n = vec![0.0; p + 1];
    let mut left = vec![0.0; p + 1];
    let mut right = vec![0.0; p + 1];
    basis_into(span, u, p, knots, &mut n, &mut left, &mut right);
    n
}

/// `basis` into `n[..=p]`, with `left` and `right` as scratch; each must hold `p + 1` values or
/// `n` stays as it was.
#[expect(
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "Spline indices are bounded by slice lengths, and max(0) makes the converted index nonnegative."
)]
fn basis_into(span: usize, u: f64, p: usize, knots: &[f64], n: &mut [f64], left: &mut [f64], right: &mut [f64]) {
    if n.len() <= p || left.len() <= p || right.len() <= p {
        return;
    }
    if let Some(x) = n.get_mut(0) {
        *x = 1.0;
    }
    for j in 1..=p {
        let k = |i: isize| knots.get(i.max(0) as usize).copied().unwrap_or(0.0);
        left[j] = u - k(span as isize + 1 - j as isize);
        right[j] = k(span as isize + j as isize) - u;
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

/// Gaussian elimination with partial pivoting. The interpolation and least-squares matrices are
/// banded, so every loop is limited to the band (lower width `kl`, upper width `ku`, measured from
/// the matrix; partial pivoting widens the upper band to at most `kl + ku`). The skipped operations
/// only combine entries that are exactly `+0.0` (they stay `+0.0` through the full sweep), so the
/// result is bit for bit that of the full sweep (for finite input that does not overflow). A matrix with full bandwidth (the cyclic matrix of
/// a closed fit) costs what it did before.
///
/// A skipped `0 * x` is not zero when `x` is NaN or infinite, so a matrix or right-hand side with
/// NaN, infinity or magnitudes above `1e100` (which could overflow) takes the full sweep, and so
/// does a back-substitution row whose banded sum is zero (skipped zero terms can flip its sign).
#[allow(clippy::needless_range_loop)]
#[expect(clippy::many_single_char_names, reason = "Gaussian elimination keeps conventional matrix/row/column notation.")]
pub(crate) fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    #[cfg(test)]
    if tests::DENSE_ORACLE.get() {
        return tests::solve_dense(a, b);
    }
    let n = b.len();
    // Per row: how far its non-zero entries reach left and right of the diagonal, and whether one
    // is NaN, infinite or large enough to overflow.
    let measure = |r: usize, row: &[f64]| {
        // Bit test, not `!= 0.0`: a stored `-0.0` is not the `+0.0` the skipped entries rely on.
        let row = row.get(..n).unwrap_or(row);
        let Some(first) = row.iter().position(|v| v.to_bits() != 0) else { return (0, 0, false) };
        let last = row.iter().rposition(|v| v.to_bits() != 0).unwrap_or(first);
        let wild = row.get(first..=last).is_some_and(|band| band.iter().any(|v| v.is_nan() || v.abs() > 1e100));
        (r.saturating_sub(first), last.saturating_sub(r), wild)
    };
    let join = |x: (usize, usize, bool), m: (usize, usize, bool)| (x.0.max(m.0), x.1.max(m.1), x.2 | m.2);
    // A last row that reaches column 0 (the cyclic matrix of a closed fit) makes every range of the
    // sweep full-width whatever the other rows hold, so they need no measuring.
    let mut m = (0usize, 0usize, false);
    for r in [0, n.saturating_sub(1)] {
        if let Some(row) = a.get(r) {
            m = join(m, measure(r, row));
        }
    }
    // (kl = n - 1 widens every range to the full matrix, so the unmeasured rows cannot matter.)
    if m.0 + 1 < n {
        m = a.iter().enumerate().take(n).fold(m, |x, (r, row)| join(x, measure(r, row)));
    }
    let (mut kl, mut ku, wild) = m;
    if wild || b.iter().any(|v| v.is_nan() || v.abs() > 1e100) {
        (kl, ku) = (n, n);
    }
    let kw = ku + kl;
    for c in 0..n {
        let end = (c + kl).min(n - 1) + 1;
        let piv = (c..end).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[piv][c].abs() < 1e-14 {
            return None;
        }
        a.swap(c, piv);
        b.swap(c, piv);
        let kend = (c + kw).min(n - 1) + 1;
        for r in c + 1..end {
            let f = a[r][c] / a[c][c];
            if f != 0.0 {
                for k in c..kend {
                    a[r][k] -= f * a[c][k];
                }
                b[r] -= f * b[c];
            }
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let end = (r + kw).min(n - 1) + 1;
        let mut s: f64 = (r + 1..end).map(|k| a[r][k] * x[k]).sum();
        if s == 0.0 && end < n {
            // The skipped terms are signed zeros; added to a zero they can flip its sign.
            s = (r + 1..n).map(|k| a[r][k] * x[k]).sum();
        }
        x[r] = (b[r] - s) / a[r][r];
    }
    Some(x)
}

#[cfg(test)]
mod tests;
