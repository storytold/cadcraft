//! Landmarks on the curve itself, independent of display tessellation.
use crate::{Bounds2, Spline, Vec2};

/// A direction change at a join, or a local X or Y limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplineLandmark {
    Corner,
    Extremum,
}

impl Spline {
    /// Visit sharp joins and, optionally, axis extrema in a search window. Evaluate
    /// each nonempty knot span separately: even a very short span can be a whole side.
    /// Positive weights let us reject distant spans using their local control hull.
    pub fn landmarks(&self, window: Bounds2, extrema: bool, mut emit: impl FnMut(SplineLandmark, Vec2)) {
        let (lo, hi) = self.domain();
        if !(self.is_valid() && hi > lo && (hi - lo).is_finite()) || self.weights.iter().any(|w| !w.is_finite() || *w <= 0.0) {
            return;
        }
        let Some(knots) = self.knots.get(self.degree..=self.control.len()) else { return };
        let spans = || {
            knots.windows(2).enumerate().filter_map(|(i, pair)| {
                let &[a, b] = pair else { return None };
                (a < b).then_some((i, a, b))
            })
        };
        let mut previous = if self.closed { spans().next_back() } else { None };
        // Bound numerical work per curve even if many spans overlap the cursor.
        let mut budget = 4096_usize;
        let mut send = |kind, point: Vec2| {
            if window.contains(point) && point.is_finite() {
                emit(kind, point);
            }
        };
        for (i, a, b) in spans() {
            let left = previous.replace((i, a, b));
            let Some(controls) = self.control.get(i..=i + self.degree) else { continue };
            if !window.intersects(&Bounds2::from_points(controls.iter().copied())) {
                continue;
            }
            if budget < 4 {
                break;
            }
            budget -= 4;
            if let Some((j, start, end)) = left {
                // A knot with multiplicity below the degree has a continuous tangent.
                // At a clamped seam or repeated knot, skip coincident handles: an
                // exported straight edge often has zero derivative at both ends.
                let join = if a == lo { !self.wraps() } else { i - j >= self.degree };
                let point = self.eval_valid(a, lo, hi);
                let Some(prior) = self.control.get(j..=j + self.degree) else { continue };
                if join && is_corner(prior, controls, point) {
                    send(SplineLandmark::Corner, point);
                }
                if extrema {
                    let before = self.side_direction(prior, end, start);
                    let after = self.side_direction(controls, a, b);
                    if turns(-before.x, after.x) || turns(-before.y, after.y) {
                        send(SplineLandmark::Extremum, point);
                    }
                }
            }
            // Positive rational bases preserve monotonicity of the control polygon.
            // In particular a horizontal or vertical line has no interior extrema.
            if extrema && (reverses(controls, Vec2::X) || reverses(controls, Vec2::Y)) {
                self.span_extrema(a, b, &mut budget, |t| send(SplineLandmark::Extremum, self.eval_valid(t, lo, hi)));
            }
        }
    }

    // Look into the adjacent span for extrema that fall exactly on a knot.
    fn side_direction(&self, controls: &[Vec2], start: f64, end: f64) -> Vec2 {
        let v = self.derivative_unchecked(start + (end - start) * 1e-6).normalized() * (end - start).signum();
        let bounds = Bounds2::from_points(controls.iter().copied());
        Vec2::new(if bounds.width() == 0.0 { 0.0 } else { v.x }, if bounds.height() == 0.0 { 0.0 } else { v.y })
    }

    // Bracket changes of sign in either derivative component. A zero sample
    // must have opposite nonzero neighbours: a flat side is not a row of extrema.
    fn span_extrema(&self, a: f64, b: f64, budget: &mut usize, mut emit: impl FnMut(f64)) {
        // A non-rational cubic has a quadratic derivative on each knot span.
        // Split at each derivative's vertex so even two closely spaced turns
        // get separate brackets. Recover the vertex from three interior samples
        // to avoid evaluating a neighbouring span at a repeated knot.
        let mut cuts = [0.0, 1.0, 1.0, 1.0];
        let cubic = self.degree == 3 && !self.is_rational();
        if cubic {
            let at = |f| self.derivative_unchecked(a + (b - a) * f);
            let (left, centre, right) = (at(0.25), at(0.5), at(0.75));
            let vertex = |axis| {
                let d = (left + right - centre * 2.0).dot(axis);
                let f = 0.5 - 0.125 * (right - left).dot(axis) / d;
                if f > 0.0 && f < 1.0 { f } else { 1.0 }
            };
            let (x, y) = (vertex(Vec2::X), vertex(Vec2::Y));
            cuts = [0.0, x.min(y), x.max(y), 1.0];
        }
        let steps = u32::try_from(self.degree).unwrap_or(64).clamp(2, 16) * 4;
        let uniform = (0..=steps).map(|i| f64::from(i) / f64::from(steps));
        let samples = cuts.into_iter().filter(|_| cubic).chain(uniform.filter(|_| !cubic));
        let mut prev: [Option<(f64, f64)>; 2] = [None, None];
        for f in samples {
            if *budget == 0 {
                return;
            }
            *budget -= 1;
            let fraction = f.clamp(1e-10, 1.0 - 1e-10);
            let t = a + (b - a) * fraction;
            let v = self.derivative_unchecked(t).normalized();
            for ((value, axis), last) in [(v.x, Vec2::X), (v.y, Vec2::Y)].into_iter().zip(&mut prev) {
                if value.abs() <= 1e-12 {
                    continue;
                }
                if let Some((mut low, sign)) = last.replace((t, value))
                    && turns(sign, value)
                {
                    let mut high = t;
                    for _ in 0..52 {
                        let mid = low.midpoint(high);
                        if mid == low || mid == high {
                            break;
                        }
                        if *budget == 0 {
                            return;
                        }
                        *budget -= 1;
                        let slope = self.derivative_unchecked(mid).dot(axis);
                        if slope == 0.0 {
                            low = mid;
                            high = mid;
                            break;
                        }
                        if turns(sign, slope) {
                            high = mid;
                        } else {
                            low = mid;
                        }
                    }
                    emit(low.midpoint(high));
                }
            }
        }
    }
}

fn is_corner(left: &[Vec2], right: &[Vec2], point: Vec2) -> bool {
    // At full multiplicity adjacent pieces can even be disconnected.
    if !left.last().is_some_and(|p| p.near(point, 1e-9)) || !right.first().is_some_and(|p| p.near(point, 1e-9)) {
        return false;
    }
    let incoming = left.iter().rev().map(|p| point - *p).find(|d| d.len() > 1e-9);
    let outgoing = right.iter().map(|p| *p - point).find(|d| d.len() > 1e-9);
    let Some((a, b)) = incoming.zip(outgoing) else { return false };
    let (a, b) = (a.normalized(), b.normalized());
    a.cross(b).abs() > 1e-5 || a.dot(b) < 0.0
}

fn reverses(controls: &[Vec2], axis: Vec2) -> bool {
    let mut sign = 0.0;
    for pair in controls.windows(2) {
        let &[a, b] = pair else { continue };
        let delta = (b - a).dot(axis);
        if turns(sign, delta) {
            return true;
        }
        if delta != 0.0 {
            sign = delta;
        }
    }
    false
}

fn turns(a: f64, b: f64) -> bool {
    a * b < 0.0
}
