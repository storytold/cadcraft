//! Wide polylines with a linetype: each dash is a filled piece of the band, gaps are empty.

use cadcraft_doc::{Linetype, LwPolyline};
use cadcraft_geom::{MAX_TESSELLATED_POINTS, Polyline, Vec2};

use crate::linetype::{self, Layout};

/// A point on the centre line: position, unit direction, half width and distance along the run.
#[derive(Clone, Copy, Debug)]
struct Sample {
    p: Vec2,
    dir: Vec2,
    hw: f64,
    s: f64,
}

/// Centre-line samples of each segment, widths interpolated as [`crate::fill::wide_polyline`]
/// does; distances start at 0 for each segment. At most about `budget` points are sampled (see
/// [`crate::fill::sample_within`]); past it segments are chords.
fn segments(p: &LwPolyline, tol: f64, budget: &mut usize) -> Vec<Vec<Sample>> {
    let pl = Polyline { vertices: p.vertices.clone(), closed: p.closed };
    let mut out = Vec::new();
    for (seg, (w0, w1)) in pl.segments().iter().zip(crate::fill::segment_widths(p)) {
        let mut pts = Vec::new();
        crate::fill::sample_within(seg, tol, budget, &mut pts);
        let m = pts.len();
        if m < 2 {
            continue;
        }
        let mut run = Vec::with_capacity(m);
        let mut s = 0.0;
        for (k, (q, dir)) in pts.iter().zip(crate::fill::directions(seg, &pts)).enumerate() {
            if let Some(prev) = k.checked_sub(1).and_then(|j| pts.get(j)) {
                s += prev.dist(*q);
            }
            let t = k as f64 / (m - 1) as f64;
            run.push(Sample { p: *q, dir, hw: (w0 + (w1 - w0) * t) / 2.0, s });
        }
        out.push(run);
    }
    out
}

/// The sample at distance `s` along `run` (clamped to its ends).
fn at(run: &[Sample], s: f64) -> Option<Sample> {
    let i = run.partition_point(|x| x.s <= s).saturating_sub(1);
    let a = *run.get(i)?;
    let Some(b) = run.get(i + 1).copied() else { return Some(a) };
    let len = b.s - a.s;
    if len <= 1e-15 {
        return Some(a);
    }
    let t = ((s - a.s) / len).clamp(0.0, 1.0);
    let dir = (a.dir + (b.dir - a.dir) * t).normalized();
    Some(Sample { p: a.p + (b.p - a.p) * t, dir, hw: a.hw + (b.hw - a.hw) * t, s })
}

/// The two band edges at a sample.
fn edges(x: &Sample) -> (Vec2, Vec2) {
    let nrm = x.dir.perp() * x.hw;
    (x.p + nrm, x.p - nrm)
}

/// How far along a closed PLINEGEN polyline, drawn from its first vertex, its second vertex lies
/// (an arc by its chords at `tol`): where the pattern stretched around it is anchored, as AutoCAD
/// lays it. 0 when the first two vertices coincide (`Polyline::segments` leaves that segment out).
pub(crate) fn second_vertex_at(p: &LwPolyline, tol: f64) -> f64 {
    let first = Polyline { vertices: p.vertices.iter().take(2).copied().collect(), closed: false };
    first.tessellate(tol).windows(2).map(|w| if let [a, b] = w { a.dist(*b) } else { 0.0 }).sum()
}

/// What [`dashed`] lays out.
#[derive(Default)]
pub(crate) struct Dashed {
    /// Triangles of the dashes (none where the polyline has no width: they would have no area).
    pub tris: Vec<Vec2>,
    /// A line across the band for each dot (a point where the band has no width).
    pub ticks: Vec<Vec<Vec2>>,
    /// The centre line of each dash.
    pub centres: Vec<Vec<Vec2>>,
    /// With PLINEGEN, the parts of the dashes where the polyline has no width, as lines.
    pub thin: Vec<Vec<Vec2>>,
    /// With PLINEGEN, where the pattern was laid, when the polyline has segments without width
    /// (none when it is drawn continuous).
    pub along: Option<Along>,
}

/// The centre line of a whole polyline that a pattern is laid along.
pub(crate) struct Along {
    pub pts: Vec<Vec2>,
    pub how: Layout,
    /// The stretches of it without width, as (start, end) distances, in order.
    pub thin: Vec<(f64, f64)>,
}

/// The dashes of a wide polyline drawn with `lt` at `scale` (see [`Dashed`]). With PLINEGEN the
/// pattern runs along the whole polyline (stretched around a closed one from its second vertex, as
/// a thin one is); otherwise it restarts at every vertex. A pattern shorter than `min_pattern` fills the whole band, as does
/// a run past a dash limit (`dash_budget`, see [`linetype::Budget`]); a pattern of gaps only draws
/// nothing.
pub(crate) fn dashed(p: &LwPolyline, tol: f64, lt: &Linetype, scale: f64, min_pattern: f64, dash_budget: &mut impl linetype::Budget) -> Dashed {
    let mut budget = MAX_TESSELLATED_POINTS;
    let mut runs = segments(p, tol, &mut budget);
    let mut how = Layout::Open;
    if p.plinegen && runs.len() > 1 {
        if p.closed {
            how = Layout::Closed { anchor: second_vertex_at(p, tol) };
        }
        let mut whole: Vec<Sample> = Vec::new();
        for run in runs {
            let base = whole.last().map(|x| x.s).unwrap_or(0.0);
            whole.extend(run.into_iter().map(|x| Sample { s: x.s + base, ..x }));
        }
        runs = vec![whole];
    }
    let mut out = Dashed::default();
    for run in &runs {
        let len = run.last().map(|x| x.s).unwrap_or(0.0);
        let laid = linetype::ranges(len, lt, scale, min_pattern, how, dash_budget);
        if p.plinegen && laid.is_some() {
            let thin: Vec<(f64, f64)> = thin_parts(run).iter().filter_map(|t| Some((t.first()?.s, t.last()?.s))).collect();
            if !thin.is_empty() {
                out.along = Some(Along { pts: run.iter().map(|x| x.p).collect(), how, thin });
            }
        }
        let dashes = laid.unwrap_or_else(|| vec![(0.0, len)]);
        for (a, b) in dashes {
            if b - a <= 1e-12 {
                if let Some(x) = at(run, a) {
                    let (l, r) = edges(&x);
                    out.ticks.push(if x.hw > 0.0 { vec![l, r] } else { vec![x.p] });
                }
                continue;
            }
            let (Some(first), Some(last)) = (at(run, a), at(run, b)) else { continue };
            // The samples strictly between a and b: `run` is ordered by `s`, so a slice, not a scan.
            let (lo, hi) = (run.partition_point(|x| x.s <= a), run.partition_point(|x| x.s < b));
            let inner = run.get(lo..hi.max(lo)).unwrap_or_default().iter().copied();
            let mut pts: Vec<Sample> = std::iter::once(first).chain(inner).chain(std::iter::once(last)).collect();
            for w in pts.windows(2) {
                if let [x, y] = w
                    && (x.hw > 0.0 || y.hw > 0.0)
                {
                    let (a0, a1) = edges(x);
                    let (b0, b1) = edges(y);
                    out.tris.extend_from_slice(&[a0, a1, b1, a0, b1, b0]);
                }
            }
            out.centres.push(pts.iter().map(|x| x.p).collect());
            if p.plinegen {
                // Where two segments meet, `last` is the outgoing one's sample: a dash ending there takes the incoming one's here.
                if let Some((x, end)) = run.get(hi).filter(|x| x.s <= b).zip(pts.last_mut()) {
                    *end = *x;
                }
                out.thin.extend(thin_parts(&pts).iter().map(|t| t.iter().map(|x| x.p).collect::<Vec<_>>()));
            }
            if out.tris.len() > 6_000_000 {
                // No dashes past here, so no linetype text either.
                if let Some(along) = &mut out.along {
                    along.thin.retain_mut(|r| {
                        r.1 = r.1.min(b);
                        r.0 <= r.1
                    });
                }
                return out;
            }
        }
    }
    out
}

/// The stretches of `pts` between samples without width. Two samples at the same place (where
/// segments meet) are no stretch: a band that narrows to nothing and widens again has none there.
fn thin_parts(pts: &[Sample]) -> Vec<Vec<Sample>> {
    let mut out: Vec<Vec<Sample>> = Vec::new();
    let mut open = false;
    for w in pts.windows(2) {
        let [x, y] = w else { continue };
        if x.hw > 0.0 || y.hw > 0.0 {
            open = false;
        } else if y.s > x.s {
            match out.last_mut() {
                Some(part) if open => part.push(*y),
                _ => out.push(vec![*x, *y]),
            }
            open = true;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_geom::PolyVertex;

    /// The centre-line samples of a dashed wide polyline stop at the budget as the filled band's
    /// do (#1922): every segment keeps a run, past the budget its two ends.
    #[test]
    fn dashed_wide_arcs_stop_sampling_at_the_budget() {
        let mut budget = 1000;
        let runs = segments(&crate::fill::tests::arcs(), 1e-9, &mut budget);
        let samples: usize = runs.iter().map(Vec::len).sum();
        assert_eq!(runs.len(), 99);
        assert!(samples <= 1000 + 4096 + 2 * 99, "{samples}");
    }

    /// The dashes of a wide arc are cut along its radii, at their ends as inside them, so their
    /// edges lie on the circles of the band.
    #[test]
    fn the_dashes_of_a_wide_arc_are_cut_radially() {
        struct Free;
        impl linetype::Budget for Free {
            fn take(&mut self, _: usize) -> bool {
                true
            }
            fn refused(&mut self) {}
        }
        let lt = Linetype::simple("DASHED", "", &[0.5, -0.25]);
        for bulge in [1.0, -1.0] {
            let vertices = [-5.0, 5.0].map(|x| PolyVertex { bulge, ..PolyVertex::new(Vec2::new(x, 0.0)) }).to_vec();
            let p = LwPolyline { vertices, closed: true, const_width: 4.0, elevation: 0.0, plinegen: false };
            // A coarse tolerance: few samples, so a direction off the tangent is far off it.
            let tris = dashed(&p, 0.1, &lt, 1.0, 0.0, &mut Free).tris;
            assert!(!tris.is_empty());
            // Each quad is [a0, a1, b1, a0, b1, b0]: (a0, a1) and (b0, b1) go across the band.
            for q in tris.chunks(6) {
                for (l, r) in [(q[0], q[1]), (q[5], q[2])] {
                    let off = l.normalized().cross(r.normalized()).abs();
                    assert!(off < 1e-3, "bulge {bulge}: {l:?} {r:?} {off}");
                }
            }
        }
    }
}
