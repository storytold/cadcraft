//! The true shape of a drawn run, kept beside its points for output that has curves of its own
//! ([`crate::Options::curves`]). The points stay as they are: everything that draws or measures a
//! list reads them, and a curve is used only for a primitive that still is the run it was kept for.

use super::{Builder, DPrim, DisplayList, Kind};
use cadcraft_geom::{Mat3, PI, Polyline, Segment, Spline, TAU, Vec2};

/// One piece of a [`Curve`], in the coordinates of the list, from the end of the piece before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CurvePiece {
    /// A straight line to this point.
    Line(Vec2),
    /// The points `center + u cos t + v sin t` for `t` from `start` to `start + sweep`: an arc of
    /// a circle or an ellipse. `u` and `v` need not be at right angles.
    Arc { center: Vec2, u: Vec2, v: Vec2, start: f64, sweep: f64 },
    /// A cubic Bézier: two control points and the end.
    Cubic(Vec2, Vec2, Vec2),
}

impl CurvePiece {
    /// The segments this piece is written with: an arc of more than three quarters of a turn
    /// takes two, as one from a point back to itself says nothing. SVG output splits further the
    /// ones near half a turn.
    pub fn segments(&self) -> usize {
        match self {
            CurvePiece::Arc { sweep, .. } if sweep.abs() > 1.5 * PI => 2,
            _ => 1,
        }
    }
}

/// A run as true curves.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    pub from: Vec2,
    pub pieces: Vec<CurvePiece>,
    /// It ends where it starts and is one closed outline.
    pub closed: bool,
}

/// The curve of the polyline primitive whose points start at `at` in [`DisplayList::verts`].
#[derive(Clone, Debug, PartialEq)]
pub struct KeptCurve {
    at: u32,
    len: u32,
    first: Vec2,
    /// The point half way along the run: a pass that moved inner points and left the ends shows.
    mid: Vec2,
    last: Vec2,
    curve: Curve,
}

fn conic_point(center: Vec2, u: Vec2, v: Vec2, t: f64) -> Vec2 {
    let (sin, cos) = t.sin_cos();
    center + u * cos + v * sin
}

impl Curve {
    /// The arc `center + u cos t + v sin t` through `xf`; `None` when it is flattened to a line
    /// or a point there, or isn't finite.
    fn conic(xf: &Mat3, center: Vec2, u: Vec2, v: Vec2, start: f64, sweep: f64) -> Option<Curve> {
        let (center, u, v) = (xf.apply(center), xf.apply_vec(u), xf.apply_vec(v));
        let area = u.cross(v).abs();
        let sound = center.is_finite() && u.is_finite() && v.is_finite() && start.is_finite() && sweep.is_finite();
        if !sound || !(area.is_finite() && area > 1e-9 * u.len() * v.len()) || sweep == 0.0 {
            return None;
        }
        let piece = CurvePiece::Arc { center, u, v, start, sweep };
        Some(Curve { from: conic_point(center, u, v, start), pieces: vec![piece], closed: sweep.abs() >= TAU - 1e-9 })
    }

    /// A circular arc of `radius`, counter-clockwise from `start` by `sweep`, through `xf`.
    pub(crate) fn arc(xf: &Mat3, center: Vec2, radius: f64, start: f64, sweep: f64) -> Option<Curve> {
        Curve::conic(xf, center, Vec2::new(radius, 0.0), Vec2::new(0.0, radius), start, sweep)
    }

    /// An elliptical arc through `xf`.
    pub(crate) fn ellipse(xf: &Mat3, e: &cadcraft_geom::Ellipse) -> Option<Curve> {
        Curve::conic(xf, e.center, e.major, e.minor(), e.start, e.sweep())
    }

    /// A segment of a polyline through `xf`, when it is an arc.
    pub(crate) fn segment(xf: &Mat3, s: &Segment) -> Option<Curve> {
        let Segment::Arc { arc, ccw } = s else { return None };
        let (start, sweep) = if *ccw { (arc.start, arc.sweep()) } else { (arc.start + arc.sweep(), -arc.sweep()) };
        Curve::arc(xf, arc.center, arc.radius, start, sweep)
    }

    /// A polyline with arc segments through `xf`, an arc within a tenth of `tol` of its chord as
    /// that chord. `None` when no arc is left: the points say as much.
    pub(crate) fn polyline(xf: &Mat3, p: &Polyline, tol: f64) -> Option<Curve> {
        let segments = p.segments();
        let from = xf.apply(segments.first()?.start());
        let mut arcs = false;
        let mut pieces = Vec::with_capacity(segments.len());
        for s in &segments {
            let arc = Curve::segment(xf, s).and_then(|c| c.pieces.first().copied()).filter(|piece| {
                let CurvePiece::Arc { center, u, v, start, sweep } = *piece else { return false };
                let at = |k: f64| conic_point(center, u, v, start + sweep * k);
                at(0.5).dist(at(0.0).mid(at(1.0))) > tol / 10.0
            });
            arcs |= arc.is_some();
            pieces.push(arc.unwrap_or_else(|| CurvePiece::Line(xf.apply(s.end()))));
        }
        let finite = from.is_finite() && pieces.iter().all(|c| !matches!(c, CurvePiece::Line(q) if !q.is_finite()));
        (arcs && finite).then_some(Curve { from, pieces, closed: p.closed })
    }

    /// A spline through `xf` as cubics within `tol` of it, at most `max` of them
    /// ([`Spline::cubics`]).
    pub(crate) fn spline(xf: &Mat3, s: &Spline, tol: f64, max: usize) -> Option<Curve> {
        let placed = Spline { control: s.control.iter().map(|c| xf.apply(*c)).collect(), ..s.clone() };
        let cubics = placed.cubics(tol, max)?;
        let from = cubics.first()?[0];
        let mut end = from;
        let mut pieces = Vec::with_capacity(cubics.len());
        for [start, c1, c2, to] in cubics {
            // A jump of the curve, drawn as a line as the points draw it.
            if start.dist(end) > tol {
                pieces.push(CurvePiece::Line(start));
            }
            pieces.push(CurvePiece::Cubic(c1, c2, to));
            end = to;
        }
        Some(Curve { from, closed: s.closed && end.dist(from) <= tol, pieces })
    }

    /// A lone open arc no further than a tenth of `tol` from its chord.
    fn is_flat(&self, tol: f64) -> bool {
        let [CurvePiece::Arc { center, u, v, start, sweep }] = *self.pieces.as_slice() else { return false };
        let at = |k: f64| conic_point(center, u, v, start + sweep * k);
        !self.closed && sweep.abs() < PI && at(0.5).dist(at(0.0).mid(at(1.0))) <= tol / 10.0
    }

    fn segments(&self) -> usize {
        self.pieces.iter().map(CurvePiece::segments).sum()
    }

    /// The part of a single arc that the points `dash` (three or more, in the arc's direction)
    /// sample: `None` unless each is within `slack` of it, in order.
    fn part(&self, dash: &[Vec2], slack: f64) -> Option<Curve> {
        let [CurvePiece::Arc { center, u, v, sweep, .. }] = self.pieces.as_slice() else { return None };
        let (center, u, v, sweep) = (*center, *u, *v, *sweep);
        let (&first, rest) = dash.split_first()?;
        if rest.len() < 2 {
            return None;
        }
        let start = conic_angle(center, u, v, first);
        let (mut before, mut total) = (start, 0.0);
        for &q in dash {
            let t = conic_angle(center, u, v, q);
            let step = (t - before + PI).rem_euclid(TAU) - PI;
            let off = q.dist(conic_point(center, u, v, t));
            if step * sweep.signum() < -1e-9 || off.is_nan() || off > slack {
                return None;
            }
            total += step;
            before = t;
        }
        if total * sweep.signum() <= 0.0 || total.abs() > sweep.abs() + 1e-6 {
            return None;
        }
        let piece = CurvePiece::Arc { center, u, v, start, sweep: total };
        Some(Curve { from: conic_point(center, u, v, start), pieces: vec![piece], closed: false })
    }

    /// How far the chords of the whole run `pts` stray from a single arc, with some room.
    fn sag(&self, pts: &[Vec2]) -> f64 {
        let [CurvePiece::Arc { center, u, v, .. }] = self.pieces.as_slice() else { return 0.0 };
        let off = |q: Vec2| q.dist(conic_point(*center, *u, *v, conic_angle(*center, *u, *v, q)));
        let sag = pts.windows(2).filter_map(|w| w.first().zip(w.get(1))).map(|(a, b)| off(a.mid(*b))).fold(0.0, f64::max);
        sag * 1.5 + 1e-9 * u.len().max(v.len())
    }
}

/// The `t` of the point of `center + u cos t + v sin t` in the direction of `q`.
fn conic_angle(center: Vec2, u: Vec2, v: Vec2, q: Vec2) -> f64 {
    let d = q - center;
    let det = u.cross(v);
    (u.cross(d) / det).atan2(d.cross(v) / det)
}

impl DisplayList {
    /// The true shape of polyline primitive `p`, when the list was built with
    /// [`crate::Options::curves`] and the primitive has one.
    pub fn curve(&self, p: &DPrim) -> Option<&Curve> {
        if p.kind != Kind::Polyline {
            return None;
        }
        let kept = self.curves.get(self.curves.binary_search_by_key(&p.start, |k| k.at).ok()?)?;
        let pts = self.points(p);
        (p.len == kept.len && pts.first() == Some(&kept.first) && pts.last() == Some(&kept.last) && pts.get(pts.len() / 2) == Some(&kept.mid))
            .then_some(&kept.curve)
    }

    /// Keep `curve` for the points from `at`, `len` of them, the last appended ones so far.
    fn keep(&mut self, at: u32, len: u32, curve: Curve) {
        let run = self.verts.get(at as usize..at as usize + len as usize).unwrap_or(&[]);
        if let (Some(&first), Some(&mid), Some(&last)) = (run.first(), run.get(run.len() / 2), run.last())
            && self.curves.last().is_none_or(|k| k.at < at)
        {
            self.curves.push(KeptCurve { at, len, first, mid, last, curve });
        }
    }

    /// After a clip of primitive `p` of `src` appended the points from `at`: when they are the
    /// whole run, its curve goes with them.
    pub(crate) fn carry_curve(&mut self, src: &DisplayList, p: &DPrim, at: usize) {
        let Some(curve) = src.curve(p) else { return };
        let (run, cut) = (src.points(p), self.verts.get(at..).unwrap_or(&[]));
        // A clip to an outline rebuilds an uncut point as `a + (b - a)`, off by a last bit of the
        // run's largest number. Nothing wider: far from the origin it would pass a trimmed end.
        let scale = run.iter().fold(0.0_f64, |m, q| m.max(q.x.abs()).max(q.y.abs()));
        let slack = 4.0 * f64::EPSILON * scale;
        if run.len() == cut.len()
            && run.iter().zip(cut).all(|(a, b)| (a.x - b.x).abs() <= slack && (a.y - b.y).abs() <= slack)
            && let (Ok(at), Ok(len)) = (u32::try_from(at), u32::try_from(cut.len()))
        {
            self.keep(at, len, curve.clone());
        }
    }

    /// Take the curves of `src`, whose points are appended after the `verts` points here.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn append_curves(&mut self, src: Vec<KeptCurve>, verts: u32) {
        self.curves.extend(src.into_iter().map(|k| KeptCurve { at: k.at.saturating_add(verts), ..k }));
    }

    /// Drop the curves of points past the first `verts`.
    pub(crate) fn truncate_curves(&mut self, verts: usize) {
        self.curves.retain(|k| (k.at as usize) < verts);
    }
}

impl Builder<'_> {
    /// `run` (in the context's coordinates) has just been stroked, as the primitives from
    /// `before`: keep its true shape `curve` for a primitive that is the whole run, and the part
    /// of an arc for each dash of it. Nothing without [`crate::Options::curves`].
    pub(crate) fn keep_curve(&mut self, before: usize, xf: &Mat3, run: &[Vec2], curve: impl FnOnce() -> Option<Curve>) {
        if !self.opts.curves || self.list.prims.len() <= before {
            return;
        }
        // An arc within a tenth of the tolerance of its chord is left as its points: a viewer
        // finds a huge circle poorly from its ends.
        let Some(curve) = curve().filter(|c| !c.is_flat(self.opts.tolerance)) else { return };
        let placed: Vec<Vec2> = run.iter().map(|q| xf.apply(*q)).collect();
        let mut slack = None;
        for i in before..self.list.prims.len() {
            let Some(p) = self.list.prims.get(i).copied().filter(|p| p.kind == Kind::Polyline) else { continue };
            let pts = self.list.points(&p);
            let whole = pts.len() == placed.len() && pts.first() == placed.first() && pts.last() == placed.last();
            let found = if whole {
                // Never more nodes than the points have.
                (curve.segments() < pts.len()).then(|| curve.clone())
            } else {
                let slack = *slack.get_or_insert_with(|| curve.sag(&placed));
                curve.part(pts, slack)
            };
            if let Some(found) = found {
                self.list.keep(p.start, p.len, found);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Options, build};
    use cadcraft_doc::{Circle, Common, Drawing, EntityKind, Space};
    use cadcraft_geom::Vec3;

    /// Asking for curves changes no point of the list, and a list not asked keeps none.
    #[test]
    fn curves_are_kept_beside_the_points_and_only_when_asked_for() {
        let mut d = Drawing::new_metric();
        // Enough entities that the list is built in parts and joined.
        for i in 0..600 {
            let circle = Circle { center: Vec3::new(f64::from(i) * 3.0, 0.0, 0.0), radius: 1.0 };
            d.add(&Space::Model, Common::default(), EntityKind::Circle(circle)).unwrap();
        }
        let plain = build(&d, &Space::Model, &Options::default());
        let curved = build(&d, &Space::Model, &Options { curves: true, ..Options::default() });
        assert_eq!(plain.curves.capacity(), 0);
        assert_eq!(plain.verts, curved.verts);
        assert_eq!(plain.prims.len(), curved.prims.len());
        assert_eq!(curved.curves.len(), 600);
        assert!(curved.prims.iter().all(|p| curved.curve(p).is_some()));
    }
}

#[cfg(test)]
mod clipped {
    use crate::clip::PolyClip;
    use crate::{DisplayList, Options, build, build_plot};
    use cadcraft_doc::{Circle, Common, Drawing, EntityKind, Space};
    use cadcraft_geom::{Vec2, Vec3};

    fn a_circle(center: f64) -> Drawing {
        let mut d = Drawing::new_metric();
        let circle = Circle { center: Vec3::new(center, 0.0, 0.0), radius: 1000.0 };
        d.add(&Space::Model, Common::default(), EntityKind::Circle(circle)).unwrap();
        d
    }

    /// A clip that moves an end by half a unit is another run, however far out it is.
    #[test]
    fn a_curve_goes_only_with_the_points_it_was_kept_for() {
        let src = build(&a_circle(1.0e12), &Space::Model, &Options { curves: true, ..Options::default() });
        let p = src.prims[0];
        assert!(src.curve(&p).is_some());
        for (moved, kept) in [(0.0, true), (0.5, false)] {
            let mut dst = DisplayList { verts: src.verts.clone(), ..DisplayList::default() };
            dst.verts[0] += Vec2::new(-moved, 0.0);
            dst.carry_curve(&src, &p, 0);
            assert_eq!(dst.curve(&p).is_some(), kept, "moved {moved}");
        }
    }

    /// An outline that holds the whole run takes its curve with it, though it rebuilds the points.
    #[test]
    fn a_run_inside_an_outline_keeps_its_curve() {
        for center in [0.0, 1.0e6] {
            let src = build(&a_circle(center), &Space::Model, &Options { curves: true, ..Options::default() });
            let p = src.prims[0];
            let outline = [(-5000.0, -5000.0), (5000.0, -4000.0), (4000.0, 5000.0), (-4000.0, 4000.0)];
            let outline = outline.map(|(x, y)| Vec2::new(center + x, y));
            let pieces = PolyClip::new(&outline).unwrap().clip_polyline(src.points(&p));
            assert_eq!(pieces.len(), 1);
            let mut dst = DisplayList { verts: pieces[0].clone(), ..DisplayList::default() };
            dst.carry_curve(&src, &p, 0);
            assert!(dst.curve(&p).is_some(), "at {center}");
        }
    }

    /// A view twist turns the points; the curves kept for them are dropped.
    #[test]
    fn a_twisted_list_keeps_no_curves() {
        let options = Options { curves: true, view_twist: 1.0, view_center: Vec2::ZERO, ..Options::default() };
        for list in [build(&a_circle(0.0), &Space::Model, &options), build_plot(&a_circle(0.0), &Space::Model, &options)] {
            assert!(!list.prims.is_empty() && list.curves.is_empty());
        }
    }
}
