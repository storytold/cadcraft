use super::{Ellipse, EntityKind, Line, Result, Segment, TAU, Vec2, ccw_sweep, curve_edits, curves, intersect_ext, line, norm_angle, other, v3};

// =====================================================================================
// TRIM / EXTEND for ellipses, splines and unbounded lines
// =====================================================================================

pub(super) fn ellipse_of(e: &cadcraft_doc::Ellipse) -> Ellipse {
    Ellipse { center: e.center.xy(), major: e.major.xy(), ratio: e.ratio, start: e.start, end: e.end }
}

pub(super) fn ellipse_kind(e: &Ellipse) -> EntityKind {
    EntityKind::Ellipse(cadcraft_doc::Ellipse { center: v3(e.center), major: v3(e.major), ratio: e.ratio, start: e.start, end: e.end })
}

/// Intersections of a sampled curve `eval(t)` (derivative `deriv`, parameters `ts`) with the
/// cutting segments, as curve parameters refined by bisection on the exact curve. Points where
/// the curve only touches a segment come from [`touches`]: no chord of a convex curve crosses
/// its tangent.
fn hits_on(eval: &dyn Fn(f64) -> Vec2, deriv: &dyn Fn(f64) -> Vec2, ts: &[f64], cut: &[Segment]) -> Vec<f64> {
    let mut out = Vec::new();
    for w in ts.windows(2) {
        let (Some(t0), Some(t1)) = (w.first().copied(), w.get(1).copied()) else { continue };
        let (a, b) = (eval(t0), eval(t1));
        let sg = Segment::Line(Line::new(a, b));
        for c in cut {
            for x in intersect_ext(&sg, c, false) {
                let f = Line::new(a, b).param_of(x).clamp(0.0, 1.0);
                out.push(refine_hit(eval, c, t0, t1, t0 + (t1 - t0) * f));
            }
        }
    }
    let pts: Vec<Vec2> = ts.iter().map(|t| eval(*t)).collect();
    for c in cut {
        out.extend(touches(eval, deriv, ts, &pts, c));
    }
    out
}

/// Parameters where the sampled curve touches `c` without crossing it (#3844). A candidate is a
/// sample whose distance to `c` is no larger than its neighbours', all on one side of `c` (a
/// sign change is a crossing, which the chords find). The distance is smallest where its slope
/// changes sign, in one of the chords on either side of the sample; a touch is that smallest
/// distance within rounding of zero, at a point on `c`. A closed curve's first and last samples
/// are neighbours.
fn touches(eval: &dyn Fn(f64) -> Vec2, deriv: &dyn Fn(f64) -> Vec2, ts: &[f64], pts: &[Vec2], c: &Segment) -> Vec<f64> {
    let n = pts.len();
    let (Some(first), Some(last)) = (pts.first(), pts.last()) else { return Vec::new() };
    let size = pts.iter().fold(0.0_f64, |m, p| m.max(p.dist(*first)));
    let closed = n > 2 && first.dist(*last) <= 1e-12 * size;
    let d: Vec<f64> = pts.iter().map(|p| side_of(c, *p)).collect();
    let slope = |t: f64| slope_of(c, eval(t), deriv(t));
    // The neighbours of sample `i` as (sample, chord start, chord end); a closed curve's last
    // sample repeats its first, so it is skipped and sample 0 looks back from it.
    let neighbours = |i: usize| -> [Option<(usize, f64, f64)>; 2] {
        let back = if i > 0 { Some(i - 1) } else { closed.then(|| n.saturating_sub(2)) };
        let back_end = if i == 0 { n.saturating_sub(1) } else { i };
        [
            back.and_then(|j| Some((j, *ts.get(j)?, *ts.get(back_end)?))),
            (i + 1 < n).then_some(i + 1).and_then(|j| Some((j, *ts.get(i)?, *ts.get(j)?))),
        ]
    };
    let mut out = Vec::new();
    for i in 0..if closed { n.saturating_sub(1) } else { n } {
        let Some(&di) = d.get(i) else { continue };
        let near = neighbours(i);
        let is_low = near.iter().flatten().all(|(j, ..)| d.get(*j).is_some_and(|dj| di * dj > 0.0 && di.abs() <= dj.abs()));
        if !is_low || near.iter().all(Option::is_none) {
            continue;
        }
        let best = near
            .iter()
            .flatten()
            .filter_map(|(_, a, b)| slope_root(&slope, *a, *b))
            .min_by(|x, y| side_of(c, eval(*x)).abs().total_cmp(&side_of(c, eval(*y)).abs()));
        let Some(t) = best else { continue };
        let p = eval(t);
        if side_of(c, p).abs() <= touch_tol(size, p) && on_segment(c, p) {
            out.push(t);
        }
    }
    out
}

/// Where a spline is cut: the parameter and, for a cut at an end of a cutting segment that the spline
/// runs along, that segment and which end it is.
type Cut = (f64, Option<(usize, bool)>);

/// Whether two cuts are at the two ends of one segment, so two places however close they are: an arc
/// can almost close.
fn at_both_ends(a: &Cut, b: &Cut) -> bool {
    matches!((a.1, b.1), (Some((c, end)), Some((d, other))) if c == d && end != other)
}

/// Parameters where the spline `sp` meets the cutting segments: from its samples ([`sample_cuts`])
/// and from the exact solver. The solver finds two crossings between two samples, but stops after
/// very many; the samples miss those, but none where the spline ends up on the other side. The
/// solver also returns near misses within its wider tolerance, so only its hits where the spline
/// changes side of the segment count. A closed spline cut where it starts and ends is given both
/// ends of its domain. Also whether the whole spline runs along one of the segments.
fn spline_hits(sp: &cadcraft_geom::Spline, curve: &cadcraft_geom::PreparedSpline, cut: &[Segment]) -> (Vec<Cut>, bool) {
    let (lo, hi) = sp.domain();
    // A closed spline can end a last digit away from its start, which would hide a side change there.
    let start = curve.eval(lo);
    let spread = sp.control.iter().fold(0.0_f64, |m, p| m.max(p.dist(start)));
    let joins = sp.closed && start.dist(curve.eval(hi)) <= touch_tol(spread, start);
    let eval = |t: f64| if joins && t >= hi { start } else { curve.eval(t) };
    let step = 1e-7 * (hi - lo);
    let n = 512;
    let mut ts: Vec<f64> = (0..=n).map(|i| lo + (hi - lo) * i as f64 / n as f64).collect();
    ts.extend(sp.knots.iter().filter(|k| **k > lo && **k < hi));
    ts.sort_by(f64::total_cmp);
    ts.dedup();
    let pts: Vec<Vec2> = ts.iter().map(|t| eval(*t)).collect();
    let size = pts.iter().fold(0.0_f64, |m, p| m.max(p.dist(eval(lo))));
    let mut out: Vec<Cut> = Vec::new();
    let mut along = false;
    for (i, c) in cut.iter().enumerate() {
        let finer = samples_off(&eval, (&ts, &pts), size, sp.degree, c);
        let (ts, pts) = finer.as_ref().map_or((&ts, &pts), |(t, p)| (t, p));
        let crosses = |t: f64| side_of(c, eval((t - step).max(lo))) * side_of(c, eval((t + step).min(hi))) < 0.0;
        let rests = rests_on(ts, pts, size, c);
        let mut found = sample_cuts(&eval, &|t| curve.derivative(t), (ts, pts), size, &rests, c);
        let whole = rests.iter().any(|r| !r.spot && r.before.is_none() && r.after.is_none());
        // Two samples in a row, further apart than rounding: a spline in line with the edge can also
        // only touch its end.
        along |= whole && pts.iter().zip(pts.iter().skip(1)).any(|(p, q)| p.dist(*q) > 1e-9 * size && on_segment(c, *p) && on_segment(c, *q));
        if sp.closed && !whole && cut_at_seam(&rests) && on_segment(c, eval(lo)) {
            // The same contact can have been found just beside that point: a touch at a very flat angle.
            found.retain(|t| !touches_from_seam(&eval, *t, (lo, hi), size, c));
            found.extend([lo, hi]);
        }
        // Compared with the crossings only: the two ends of an arc that almost closes are close, too.
        let mut ends = Vec::new();
        for (t, end) in edge_ends(&eval, ts, &rests, size, c, sp.closed) {
            let p = eval(t);
            let known = found.iter().any(|f| (f - t).abs() <= step && eval(*f).dist(p) <= 1e-7 * size);
            // Another edge can run on from there, such as the next segment of a polyline.
            if !known && !cut.iter().any(|next| runs_on(c, end, next, size)) {
                ends.push((t, Some((i, end))));
            }
        }
        for (t, p) in curve.intersect_segment_in_box(c, None, &mut { usize::MAX }) {
            let resting = rests.get(rests.partition_point(|r| r.to < t)).is_some_and(|r| r.from <= t);
            let known = || found.iter().chain(ends.iter().map(|(t, _)| t)).any(|f| (f - t).abs() <= step && eval(*f).dist(p) <= 1e-7 * size);
            if on_segment(c, p) && !resting && crosses(t) && !known() {
                found.push(t);
            }
        }
        out.extend(found.into_iter().map(|t| (t, None)));
        out.extend(ends);
    }
    (out, along)
}

/// Where the curve passes an end of the cutting segment `c` within a stretch along its line or
/// circle: the parameter, and which end it is, as in [`past_end`] (#5386). One that only comes to
/// the end, within rounding of `size`, and turns back does not pass it, and neither does one that
/// starts or stops there. A `closed` curve goes on from its last sample to its first.
fn edge_ends(eval: &dyn Fn(f64) -> Vec2, ts: &[f64], rests: &[Rest], size: f64, c: &Segment, closed: bool) -> Vec<(f64, bool)> {
    /// Where the curve is on one side of the place where it meets an end.
    enum Goes {
        /// Clear of the end: past it or not.
        Along(bool),
        /// Off the segment's line or circle.
        Off,
        /// Nowhere: the curve starts or stops.
        Nowhere,
    }
    let mut out = Vec::new();
    let tol = match c {
        Segment::Line(_) => 1e-9 * size,
        Segment::Arc { arc, .. } => 1e-9 * size / arc.radius,
    };
    let samples = |r: &Rest| ts.iter().copied().filter(|t| (r.from..=r.to).contains(t)).map(|t| (t, eval(t))).collect::<Vec<_>>();
    let clear = |f: &f64| f.abs() > tol;
    for r in rests.iter().filter(|r| !r.spot) {
        let run = samples(r);
        for end in [false, true] {
            let past: Vec<f64> = run.iter().map(|(_, p)| past_end(c, end, *p)).collect();
            // Where the curve goes from the first sample of the run (`back`) or from its last.
            let goes_on = |back: bool| {
                if (if back { r.before } else { r.after }).is_some() {
                    return Goes::Off;
                }
                if !closed {
                    return Goes::Nowhere;
                }
                let next = if back { rests.last().filter(|n| n.after.is_none()) } else { rests.first().filter(|n| n.before.is_none()) };
                let mut over: Vec<f64> = next.map(samples).unwrap_or_default().iter().map(|(_, p)| past_end(c, end, *p)).collect();
                if back {
                    over.reverse();
                }
                over.into_iter().find(clear).map_or(Goes::Off, |f| Goes::Along(f > 0.0))
            };
            for (i, (((a, _), (b, _)), (fa, fb))) in run.iter().zip(run.iter().skip(1)).zip(past.iter().zip(past.iter().skip(1))).enumerate() {
                // On a circle the sign also changes across from the end: that is no end.
                let across = matches!(c, Segment::Arc { .. }) && (fa - fb).abs() >= std::f64::consts::PI;
                if (*fa > 0.0) == (*fb > 0.0) || across {
                    continue;
                }
                // From the samples nearest to these two that are clear of the end.
                let (before, after) = past.split_at(i + 1);
                let from = before.iter().copied().rev().find(clear).map_or_else(|| goes_on(true), |f| Goes::Along(f > 0.0));
                let to = after.iter().copied().find(clear).map_or_else(|| goes_on(false), |f| Goes::Along(f > 0.0));
                let passes = match (from, to) {
                    (Goes::Nowhere, _) | (_, Goes::Nowhere) => false,
                    (Goes::Along(f), Goes::Along(g)) => f != g,
                    _ => true,
                };
                if !passes {
                    continue;
                }
                let (mut a, mut b) = (*a, *b);
                for _ in 0..80 {
                    let m = (a + b) / 2.0;
                    if (past_end(c, end, eval(m)) > 0.0) == (*fa > 0.0) {
                        a = m;
                    } else {
                        b = m;
                    }
                }
                // The side still on the segment.
                out.push((if *fa > 0.0 { b } else { a }, end));
            }
        }
    }
    out
}

/// Whether the edge `next` runs on from one end of `c` (its second with `end`) along the same line
/// or circle: it is there at that end, within rounding of `size` and of the coordinates, and just
/// past it. That is measured in the drawing, so that a gap between the edges counts however fast a curve crosses it.
fn runs_on(c: &Segment, end: bool, next: &Segment, size: f64) -> bool {
    let gap = 1e-9 * size + touch_tol(0.0, next.at(0.0));
    let len = next.len();
    // An edge no longer than the gap has no direction to run on in.
    if len <= gap {
        return false;
    }
    // Not across the opening of an arc that is almost a circle, which would lead back onto the arc.
    let opening = |s: &Segment| match s {
        Segment::Arc { arc, .. } if arc.sweep() < TAU - 1e-9 => (TAU - arc.sweep()) * arc.radius,
        _ => f64::INFINITY,
    };
    let d = (1e-7 * size).min(len / 2.0).min(opening(c) / 2.0).min(opening(next) / 2.0);
    // The end, the point `d` past it and how far past an end of `next` still counts as on it.
    let (at, ahead, slack) = match (c, next) {
        (Segment::Line(l), Segment::Line(_)) => {
            let (from, to) = if end { (l.a, l.b) } else { (l.b, l.a) };
            (to, to + (to - from) / l.len().max(1e-300) * d, gap)
        }
        (Segment::Arc { arc, .. }, Segment::Arc { arc: o, .. }) if arc.center.dist(o.center) <= 1e-6 * size => {
            let (angle, way) = if end { (arc.end, 1.0) } else { (arc.start, -1.0) };
            let point = |a: f64| Vec2::polar(arc.center, arc.radius, a);
            (point(angle), point(angle + way * d / arc.radius), gap / o.radius)
        }
        _ => return false,
    };
    // How far a point is past the nearer end of `next`. On an arc that is measured from its middle: a
    // point on an arc of more than half a circle can be nearer to an end the other way round.
    let over = |p: Vec2| match next {
        Segment::Line(_) => past_end(next, false, p).max(past_end(next, true, p)),
        Segment::Arc { arc: o, .. } => {
            let half = o.sweep() / 2.0;
            let off = norm_angle(o.center.angle_to(p) - (o.start + half));
            off.min(TAU - off) - half
        }
    };
    let there = over(at) <= slack && side_of(next, at).abs() <= gap;
    there && over(ahead) <= 0.0 && side_of(next, ahead).abs() <= touch_tol(size, ahead)
}

/// How far a point on the line or circle of `c` is past one end of `c` (its second with `end`): a
/// length on a line, the shorter way round as an angle on a circle; negative on the side of `c`. A
/// full circle has no ends, and no point is past them.
fn past_end(c: &Segment, end: bool, p: Vec2) -> f64 {
    match c {
        Segment::Line(l) => {
            let u = (l.b - l.a) / l.len().max(1e-300);
            if end { (p - l.b).dot(u) } else { (l.a - p).dot(u) }
        }
        Segment::Arc { arc, .. } if arc.sweep() >= TAU - 1e-9 => -1.0,
        Segment::Arc { arc, .. } => {
            let at = arc.center.angle_to(p);
            let past = norm_angle(if end { at - arc.end } else { arc.start - at });
            if past > std::f64::consts::PI { past - TAU } else { past }
        }
    }
}

/// Whether a closed curve with these `rests` on a cutting segment is cut where it starts and ends:
/// it is on the segment there, and doesn't run along it on both sides of that point.
fn cut_at_seam(rests: &[Rest]) -> bool {
    let (first, last) = (rests.first().filter(|r| r.before.is_none()), rests.last().filter(|r| r.after.is_none()));
    (first.is_some() || last.is_some()) && (first.is_none_or(|r| r.spot) || last.is_none_or(|r| r.spot))
}

/// Whether the hit `t` of a closed curve on `c`, next to the end of its domain `lo..hi` that rests on
/// `c`, is that same contact: the curve stays on `c` in between, over no more than the length within
/// which a curve of this `size` is that close to a line it touches.
fn touches_from_seam(eval: &dyn Fn(f64) -> Vec2, t: f64, (lo, hi): (f64, f64), size: f64, c: &Segment) -> bool {
    let seam = if t - lo < hi - t { lo } else { hi };
    let between = eval((t + seam) / 2.0);
    let tol = touch_tol(size, between);
    eval(t).dist(eval(seam)) <= 4.0 * (size * tol).sqrt() && (t - seam).abs() * 512.0 <= hi - lo && side_of(c, between).abs() <= tol
}

/// The samples `ts`, `pts` of a spline of `degree` with more of them where two in a row are on `c`
/// but the spline leaves it in between, so that a run of samples on `c` is a stretch along it; none
/// if there is no such place. Between two knots a spline meets a line at most `degree` times and a
/// circle at most twice as often, unless it runs along it, so that many points tell; for a high
/// degree 16 do.
fn samples_off(eval: &dyn Fn(f64) -> Vec2, (ts, pts): (&[f64], &[Vec2]), size: f64, degree: usize, c: &Segment) -> Option<(Vec<f64>, Vec<Vec2>)> {
    let on = |p: &Vec2| side_of(c, *p).abs() <= touch_tol(size, *p);
    let n = (2 * degree).min(16);
    let mut more: Vec<(f64, Vec2)> = Vec::new();
    for ((a, p), (b, q)) in ts.iter().zip(pts).zip(ts.iter().zip(pts).skip(1)) {
        if on(p) && on(q) {
            let inner = (1..n).map(|i| a + (b - a) * i as f64 / n as f64).map(|t| (t, eval(t)));
            more.extend(inner.filter(|(t, p)| a < t && t < b && !on(p)));
        }
    }
    if more.is_empty() {
        return None;
    }
    more.extend(ts.iter().copied().zip(pts.iter().copied()));
    more.sort_by(|x, y| x.0.total_cmp(&y.0));
    Some(more.into_iter().unzip())
}

/// A run of samples within rounding of a cutting segment's line or circle.
struct Rest {
    /// Parameters of its first and last sample.
    from: f64,
    to: f64,
    /// The samples just before and after it, off the segment; none at an end of the curve.
    before: Option<usize>,
    after: Option<usize>,
    /// Whether the samples are all at one place: a touch or a crossing, not a stretch along it.
    spot: bool,
}

/// The [`Rest`]s of the sampled curve of size `size` on `c`, in order.
fn rests_on(ts: &[f64], pts: &[Vec2], size: f64, c: &Segment) -> Vec<Rest> {
    let on = |p: &Vec2| side_of(c, *p).abs() <= touch_tol(size, *p);
    let mut out = Vec::new();
    let mut next = 0;
    while let Some(first) = pts.iter().skip(next).position(on).map(|i| next + i) {
        let run = pts.iter().skip(first).take_while(|p| on(p)).count();
        next = first + run;
        let (Some(start), Some(from), Some(to)) = (pts.get(first), ts.get(first), ts.get(next - 1)) else { break };
        let spot = pts.iter().skip(first).take(run).all(|p| p.dist(*start) <= 1e-9 * size);
        out.push(Rest { from: *from, to: *to, before: first.checked_sub(1), after: (next < pts.len()).then_some(next), spot });
    }
    out
}

/// Parameters where the sampled curve meets `c`, as far as its samples show: where it changes side
/// between two of them, where it passes through a circle between two, where it touches `c` without
/// crossing it, and at its `rests` on `c`. A rest at one place is one cut. One along `c` is cut
/// where the curve comes to `c` and where it leaves, as a polyline is: a curve only leaves a line or
/// circle it runs along at a knot, and those are samples. An end of the curve that rests on `c` is no cut.
/// Between a rest and the sample beside it the curve can pass through a circle and cross it again.
fn sample_cuts(
    eval: &dyn Fn(f64) -> Vec2,
    deriv: &dyn Fn(f64) -> Vec2,
    (ts, pts): (&[f64], &[Vec2]),
    size: f64,
    rests: &[Rest],
    c: &Segment,
) -> Vec<f64> {
    // The parameter in `a..b` where the curve changes side, if it does.
    let change = |a: f64, b: f64| (side_of(c, eval(a)) * side_of(c, eval(b)) < 0.0).then(|| refine_hit(eval, c, a, b, a));
    let mut out = Vec::new();
    let mut ahead = rests.iter().peekable();
    for ((a, p), (b, q)) in ts.iter().zip(pts).zip(ts.iter().zip(pts).skip(1)) {
        // A sample at a rest is on neither side.
        while ahead.next_if(|r| r.to < *a).is_some() {}
        let within = || inside_between(eval, (*a, *p), (*b, *q), size, c);
        match ahead.peek() {
            // One end rests on `c` and the other is off it: only the crossing away from the rest
            // is looked for, as the rest is cut below.
            Some(r) if r.from <= *b => {
                if r.from > *a {
                    out.extend(within().and_then(|m| change(*a, m)));
                } else if r.to < *b {
                    out.extend(within().and_then(|m| change(m, *b)));
                }
            }
            _ => {
                if let Some(m) = within() {
                    out.extend(change(*a, m));
                    out.extend(change(m, *b));
                } else {
                    out.extend(change(*a, *b));
                }
            }
        }
    }
    let mut touch = touches(eval, deriv, ts, pts, c);
    touch.sort_by(f64::total_cmp);
    // Rounding makes touches of a stretch along `c`: those are none.
    let mut stray = vec![false; touch.len()];
    for r in rests {
        let (before, after) = (r.before.and_then(|i| ts.get(i)), r.after.and_then(|i| ts.get(i)));
        let near = touch.partition_point(|t| before.is_some_and(|b| t <= b))..touch.partition_point(|t| after.is_none_or(|a| t < a));
        if !r.spot {
            stray.iter_mut().take(near.end).skip(near.start).for_each(|s| *s = true);
            out.extend(before.map(|_| r.from));
            out.extend(after.map(|_| r.to));
        } else if let (Some(b), Some(a)) = (before, after)
            && near.is_empty()
        {
            out.push(change(*b, *a).unwrap_or(r.from));
        }
    }
    out.retain(|t| on_segment(c, eval(*t)));
    out.extend(touch.into_iter().zip(stray).filter(|(_, stray)| !stray).map(|(t, _)| t));
    out
}

/// A parameter between two samples, neither inside the circle of `c`, where the curve is inside it,
/// if their chord passes through the circle.
fn inside_between(eval: &dyn Fn(f64) -> Vec2, (a, p): (f64, Vec2), (b, q): (f64, Vec2), size: f64, c: &Segment) -> Option<f64> {
    let Segment::Arc { arc, .. } = c else { return None };
    let d = q - p;
    let f = (arc.center - p).dot(d) / d.len2();
    let t = a + (b - a) * f;
    let inside = |x: Vec2| side_of(c, x) < -touch_tol(size, x);
    (f > 0.0 && f < 1.0 && !inside(p) && !inside(q) && inside(p + d * f) && inside(eval(t))).then_some(t)
}

/// d/dt of [`side_of`] along a curve at a point `p` with derivative `dp`.
fn slope_of(c: &Segment, p: Vec2, dp: Vec2) -> f64 {
    match c {
        Segment::Line(l) => (l.b - l.a).cross(dp) / l.len().max(1e-300),
        Segment::Arc { arc, .. } => (p - arc.center).dot(dp) / p.dist(arc.center).max(1e-300),
    }
}

/// The parameter in `a..b` where `slope` changes sign, by bisection, or `None` if it keeps
/// one sign there.
fn slope_root(slope: &dyn Fn(f64) -> f64, a: f64, b: f64) -> Option<f64> {
    let (mut a, mut b) = (a, b);
    let (mut fa, fb) = (slope(a), slope(b));
    if !(fa.is_finite() && fb.is_finite()) || fa * fb > 0.0 {
        return None;
    }
    for _ in 0..80 {
        let m = (a + b) / 2.0;
        let fm = slope(m);
        if fa * fm <= 0.0 {
            b = m;
        } else {
            a = m;
            fa = fm;
        }
    }
    Some((a + b) / 2.0)
}

/// How far a touch point may be from the edge: the relative tolerance `line_circle` gives a
/// tangent line (about 1e-12 of the curve's size), plus a few ulps of the coordinates, so a
/// touch far from the origin is not lost to rounding.
fn touch_tol(size: f64, p: Vec2) -> f64 {
    1e-12 * size + 16.0 * f64::EPSILON * p.x.abs().max(p.y.abs())
}

/// Whether a point at a cutting edge's distance-zero lies on the edge itself, not on the
/// rest of its line or circle (the same 1e-9 end tolerance `intersect_ext` uses for lines).
/// The projection is taken directly: `Line::param_of` gives 0 for any line shorter than 1e-9,
/// which would put every point of a short edge's line on the edge.
fn on_segment(c: &Segment, p: Vec2) -> bool {
    match c {
        Segment::Line(l) => {
            let d = l.b - l.a;
            let l2 = d.len2();
            l2 > 0.0 && (-1e-9..=1.0 + 1e-9).contains(&((p - l.a).dot(d) / l2))
        }
        Segment::Arc { arc, .. } => arc.contains_angle(arc.center.angle_to(p)),
    }
}

/// Signed side of `p` relative to a cutting segment (line side, or inside/outside an arc's circle).
fn side_of(c: &Segment, p: Vec2) -> f64 {
    match c {
        Segment::Line(l) => l.side(p) / l.len().max(1e-300),
        Segment::Arc { arc, .. } => p.dist(arc.center) - arc.radius,
    }
}

fn refine_hit(eval: &dyn Fn(f64) -> Vec2, c: &Segment, t0: f64, t1: f64, guess: f64) -> f64 {
    let (mut a, mut b) = (t0, t1);
    let (mut fa, fb) = (side_of(c, eval(a)), side_of(c, eval(b)));
    if !(fa.is_finite() && fb.is_finite()) || fa * fb > 0.0 {
        return guess;
    }
    for _ in 0..60 {
        let m = (a + b) / 2.0;
        let fm = side_of(c, eval(m));
        if fa * fm <= 0.0 {
            b = m;
        } else {
            a = m;
            fa = fm;
        }
    }
    (a + b) / 2.0
}

fn ellipse_samples(ge: &Ellipse) -> Vec<f64> {
    let n = 720usize;
    let sw = ge.sweep();
    (0..=n).map(|i| ge.start + sw * i as f64 / n as f64).collect()
}

/// Trim objects that modify.rs does not handle itself (ellipses, splines, rays and xlines).
pub(crate) fn trim_other(k: &EntityKind, cut: &[Segment], pick: Vec2) -> Result<Vec<EntityKind>> {
    let none = || other(crate::cmd::modify::NO_CUT);
    match k {
        EntityKind::Ellipse(e) => {
            let ge = ellipse_of(e);
            let full = Ellipse { start: 0.0, end: TAU, ..ge };
            let eval = |t: f64| full.at_param(t);
            let params: Vec<f64> = hits_on(&eval, &|t| full.derivative(t), &ellipse_samples(&ge), cut).into_iter().map(norm_angle).collect();
            if ge.is_full() {
                let mut ps = params;
                ps.sort_by(f64::total_cmp);
                ps.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
                // One place at the end of the major axis can be found on both sides of it.
                if ps.len() > 1 && ps.first().zip(ps.last()).is_some_and(|(a, b)| a + TAU - b < 1e-9) {
                    ps.pop();
                }
                if ps.is_empty() {
                    return Err(none());
                }
                if ps.len() < 2 {
                    return Err(other("Ellipse must intersect cutting edges at two or more points."));
                }
                let tp = full.param_of(pick);
                let n = ps.len();
                for i in 0..n {
                    let (Some(a0), Some(a1)) = (ps.get(i).copied(), ps.get((i + 1) % n).copied()) else { continue };
                    if cadcraft_geom::angle_in_sweep(tp, a0, a1) {
                        return Ok(vec![ellipse_kind(&Ellipse { start: a1, end: a0, ..ge })]);
                    }
                }
                return Err(none());
            }
            let sweep = ge.sweep();
            let rel = |t: f64| norm_angle(t - ge.start);
            let mut ts: Vec<f64> = params.into_iter().map(rel).filter(|t| *t > 1e-9 && *t < sweep - 1e-9).collect();
            ts.sort_by(f64::total_cmp);
            let tp = rel(full.param_of(pick)).min(sweep);
            let lo = ts.iter().copied().filter(|t| *t < tp).fold(0.0, f64::max);
            let hi = ts.iter().copied().filter(|t| *t > tp).fold(sweep, f64::min);
            if lo == 0.0 && hi == sweep {
                return Err(none());
            }
            let mut v = Vec::new();
            if lo > 0.0 {
                v.push(ellipse_kind(&Ellipse { end: norm_angle(ge.start + lo), ..ge }));
            }
            if hi < sweep {
                v.push(ellipse_kind(&Ellipse { start: norm_angle(ge.start + hi), ..ge }));
            }
            Ok(v)
        }
        EntityKind::Spline(sp) => {
            if !sp.is_valid() {
                return Err(other("Invalid spline."));
            }
            // Not "does not intersect": Quick mode erases an object on that answer.
            let Some(curve) = cadcraft_geom::PreparedSpline::new(sp) else { return Err(other("Invalid spline.")) };
            let (lo_d, hi_d) = sp.domain();
            let (mut cuts, along) = spline_hits(sp, &curve, cut);
            let inside = |t: f64| t > lo_d + 1e-9 * (hi_d - lo_d) && t < hi_d - 1e-9 * (hi_d - lo_d);
            // Close in parameter isn't enough to be one place: a short knot span can be a long piece.
            let start = curve.eval(lo_d);
            let tol = 1e-7 * sp.control.iter().fold(0.0_f64, |m, p| m.max(p.dist(start)));
            let same = |a: f64, b: f64| curve.eval(a).dist(curve.eval(b)) <= tol;
            if sp.closed {
                // JOIN closes a spline whose ends are up to 1e-6 apart, however small the spline is
                // (half as much again here, for rounding).
                let gap = curve.eval(hi_d).dist(start);
                let reach = if gap <= 1.5e-6 { tol.max(2.0 * gap) } else { tol };
                // Both ends of the domain are the one place where the spline closes, unless an arc
                // almost closes there: its ends stay on either side.
                let seam: Vec<Cut> = cuts.iter().copied().filter(|(t, _)| !inside(*t) && curve.eval(*t).dist(start) <= reach).collect();
                for cut in cuts.iter_mut().filter(|cut| seam.contains(cut) && !seam.iter().any(|other| at_both_ends(cut, other))) {
                    cut.0 = lo_d;
                }
                // The end can pass the start by a hair, and an edge there cuts both the bit before the
                // end and the bit after the start: that is one cut.
                let hair = if gap <= reach { 2.0 * gap } else { 0.0 };
                let bit = |a: f64, b: f64| sp.clamped().and_then(|c| c.sub_between(a, b));
                let beside = |t: f64| [bit(lo_d, t), bit(t, hi_d)].iter().flatten().any(|b| b.control.iter().all(|p| p.dist(start) <= hair));
                let mut there: Vec<&mut Cut> =
                    cuts.iter_mut().filter(|(t, end)| end.is_none() && inside(*t) && curve.eval(*t).dist(start) <= hair && beside(*t)).collect();
                if !seam.is_empty() || there.len() > 1 {
                    there.iter_mut().for_each(|cut| cut.0 = lo_d);
                }
            } else {
                cuts.retain(|(t, _)| inside(*t));
            }
            cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
            cuts.dedup_by(|a, b| {
                let one = (a.0 - b.0).abs() < 1e-9 && same(a.0, b.0) && !at_both_ends(a, b);
                if one {
                    b.1 = b.1.or(a.1);
                }
                one
            });
            let ts: Vec<f64> = cuts.into_iter().map(|(t, _)| t).collect();
            // Not "does not intersect" here either: the spline meets the edge all along.
            if along && ts.is_empty() {
                return Err(other("The object lies along a cutting edge: nothing to trim."));
            }
            let tp = curves::spline_param_of(sp, pick);
            if sp.closed {
                return curve_edits::trim_closed_spline(sp, &ts, tp);
            }
            let lo = ts.iter().copied().filter(|t| *t < tp).fold(lo_d, f64::max);
            let hi = ts.iter().copied().filter(|t| *t > tp).fold(hi_d, f64::min);
            if lo == lo_d && hi == hi_d {
                return Err(none());
            }
            let mut v = Vec::new();
            if lo > lo_d
                && let Some(a) = curves::sub_spline(sp, lo_d, lo)
            {
                v.push(EntityKind::Spline(a));
            }
            if hi < hi_d
                && let Some(b) = curves::sub_spline(sp, hi, hi_d)
            {
                v.push(EntityKind::Spline(b));
            }
            Ok(v)
        }
        EntityKind::Ray(rl) | EntityKind::XLine(rl) => {
            // As in AutoCAD, a piece with two ends is a line and an unbounded one a ray (#1235).
            let xline = matches!(k, EntityKind::XLine(_));
            let (base, dir) = (rl.base.xy(), rl.dir.xy().normalized());
            // An xline is cut as two half-lines from its base: a segment starting 1e8 away puts
            // the cut points ~1e-8 off, enough for a later TRIM to see the edge again.
            let sides: &[f64] = if xline { &[1e8, -1e8] } else { &[1e8] };
            let mut ts: Vec<f64> = sides
                .iter()
                .map(|far| Segment::Line(Line::new(base, base + dir * *far)))
                .flat_map(|half| cut.iter().flat_map(move |c| intersect_ext(&half, c, false)))
                .map(|x| (x - base).dot(dir))
                .filter(|t| xline || *t > 1e-9)
                .collect();
            ts.sort_by(f64::total_cmp);
            let tp = (pick - base).dot(dir);
            let found = ts.len();
            ts.retain(|t| (t - tp).abs() > 5e-7);
            if found > 0 && ts.is_empty() {
                return Err(other("The pick is on the cut: nothing to trim."));
            }
            let lo = ts.iter().copied().rfind(|t| *t < tp);
            let hi = ts.iter().copied().find(|t| *t > tp);
            if lo.is_none() && hi.is_none() {
                return Err(none());
            }
            let ray = |p: Vec2, d: Vec2| EntityKind::Ray(cadcraft_doc::RayLine { base: v3(p), dir: v3(d) });
            let mut v = Vec::new();
            match lo {
                Some(t) if xline => v.push(ray(base + dir * t, -dir)),
                Some(t) => v.push(line(base, base + dir * t)),
                None => {}
            }
            if let Some(t) = hi {
                v.push(ray(base + dir * t, dir));
            }
            Ok(v)
        }
        _ => Err(other("Cannot trim that object.")),
    }
}

/// Extend objects that modify.rs does not handle itself (elliptical arcs, open splines and rays).
pub(crate) fn extend_other(k: &EntityKind, cut: &[Segment], pick: Vec2) -> Result<EntityKind> {
    match k {
        EntityKind::Ellipse(e) => {
            let ge = ellipse_of(e);
            if ge.is_full() {
                return Err(other("Cannot extend a closed ellipse."));
            }
            let full = Ellipse { start: 0.0, end: TAU, ..ge };
            let from_end = pick.dist(ge.at_param(ge.end)) < pick.dist(ge.at_param(ge.start));
            let eval = |t: f64| full.at_param(t);
            let hits: Vec<f64> = hits_on(&eval, &|t| full.derivative(t), &ellipse_samples(&full), cut)
                .into_iter()
                .map(norm_angle)
                .filter(|t| !cadcraft_geom::angle_in_sweep(*t, ge.start, ge.end))
                .collect();
            let t = if from_end {
                hits.iter().copied().min_by(|x, y| ccw_sweep(ge.end, *x).total_cmp(&ccw_sweep(ge.end, *y)))
            } else {
                hits.iter().copied().min_by(|x, y| ccw_sweep(*x, ge.start).total_cmp(&ccw_sweep(*y, ge.start)))
            };
            let t = t.ok_or_else(|| other("Object does not intersect an edge."))?;
            Ok(ellipse_kind(&if from_end { Ellipse { end: t, ..ge } } else { Ellipse { start: t, ..ge } }))
        }
        EntityKind::Spline(sp) => curve_edits::extend_spline(sp, cut, pick),
        EntityKind::Ray(rl) => {
            // A ray's one end is its base: EXTEND moves it back to the nearest edge (#1236).
            let (base, dir) = (rl.base.xy(), rl.dir.xy().normalized());
            let back = Segment::Line(Line::new(base, base - dir * 1e8));
            let np = cut
                .iter()
                .flat_map(|c| intersect_ext(&back, c, false))
                .filter(|x| (*x - base).dot(dir) < -1e-9)
                .min_by(|x, y| x.dist(base).total_cmp(&y.dist(base)))
                .ok_or_else(|| other("Object does not intersect an edge."))?;
            Ok(EntityKind::Ray(cadcraft_doc::RayLine { base: v3(np), dir: rl.dir }))
        }
        _ => Err(other("Cannot extend that object.")),
    }
}
