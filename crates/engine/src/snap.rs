//! Object snaps (OSNAP), polar tracking and ortho.

mod curves;
pub mod iso;
pub mod tracking;
mod viewport;

pub use viewport::ViewportPoint;

use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, Insert, MAX_BLOCK_DEPTH, Prim, Space};
use cadcraft_geom::{Bounds2, Circle, EPS, Ellipse, Mat3, PI, Segment, Vec2, intersect_ext};
use serde::Serialize;

/// OSMODE bits.
pub mod mode {
    pub const END: u32 = 1;
    pub const MID: u32 = 2;
    pub const CEN: u32 = 4;
    pub const NOD: u32 = 8;
    pub const QUA: u32 = 16;
    pub const INT: u32 = 32;
    pub const INS: u32 = 64;
    pub const PER: u32 = 128;
    pub const TAN: u32 = 256;
    pub const NEA: u32 = 512;
    pub const GCEN: u32 = 1024;
    pub const APP: u32 = 2048;
    pub const EXT: u32 = 4096;
    pub const PAR: u32 = 8192;
    /// Running snaps temporarily off (F3).
    pub const OFF: u32 = 16384;
    /// Not an OSMODE bit: snaps also find hatch objects (OSNAPHATCH = 1).
    pub const HATCH: u32 = 1 << 16;
    pub const ALL: [(u32, &str); 14] = [
        (END, "Endpoint"),
        (MID, "Midpoint"),
        (CEN, "Center"),
        (GCEN, "Geometric Center"),
        (NOD, "Node"),
        (QUA, "Quadrant"),
        (INT, "Intersection"),
        (EXT, "Extension"),
        (INS, "Insertion"),
        (PER, "Perpendicular"),
        (TAN, "Tangent"),
        (NEA, "Nearest"),
        (APP, "Apparent Intersection"),
        (PAR, "Parallel"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapHit {
    pub point: Vec2,
    pub mode: u32,
    pub name: &'static str,
    /// Model coordinates when this paper-space hit is inside a layout viewport.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub viewport: Option<ViewportPoint>,
    /// A deferred tangent/perpendicular: `point` is only provisional (the nearest point on the
    /// curve) until the other end of the line is known. See [`resolve_deferred`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deferred: Option<Deferred>,
    /// The entity the snap point lies on (for an intersection, the first of the two), whose Z
    /// the picked point takes.
    #[serde(skip)]
    pub source: Option<SnapSource>,
}

/// What a snap point lies on: an object of the drawing and, for one inside a block reference,
/// the object in the block it came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapSource {
    /// The drawing's object (for a block's contents, the reference).
    pub handle: Handle,
    pub leaf: Option<BlockLeaf>,
}

/// An object inside a block reference and how the reference places it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockLeaf {
    /// The object, in its block.
    pub handle: Handle,
    /// From drawing coordinates to the block's, seen from above.
    pub to_block: Mat3,
    /// The drawing Z of a block Z `z` is `z0 + zs * z`.
    pub z0: f64,
    pub zs: f64,
}

impl SnapHit {
    fn plain(mode: u32, point: Vec2) -> SnapHit {
        SnapHit { point, mode, name: name_of(mode), viewport: None, deferred: None, source: None }
    }

    /// The same snap as `o`, for a Tab list without repeats: the same mode at the same point
    /// (within a millionth of `aperture`), deferred or not alike (and if deferred, on the same
    /// curve), and from the same source (this space, or one viewport). Overlapping viewports can
    /// show different model points at one paper point; each stays a candidate, since DIST
    /// measures in the model units of the viewport picked.
    pub(crate) fn same(&self, o: &SnapHit, aperture: f64) -> bool {
        self.mode == o.mode
            // Deferred snaps on different curves at one provisional point stay apart: the line
            // drawn from each depends on its curve.
            && self.deferred.map(|d| d.curve) == o.deferred.map(|d| d.curve)
            && self.viewport.map(|v| v.viewport) == o.viewport.map(|v| v.viewport)
            && self.point.near(o.point, aperture * 1e-6)
    }

    /// The command input a pick at this snap gives: a deferred snap or a plain point.
    pub fn input(&self) -> crate::Input {
        match self.deferred {
            Some(d) => crate::Input::Deferred(d),
            None => crate::Input::Point(self.point),
        }
    }
}

/// The curve a deferred snap refers to.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SnapCurve {
    /// A circle, or the circle an arc lies on; an arc's sweep is carried by [`SnapCurve::Arc`].
    Circle { center: Vec2, radius: f64 },
    /// An arc: the points of `Circle { center, radius }` swept CCW from `start` to `end` (radians).
    Arc { center: Vec2, radius: f64, start: f64, end: f64 },
    /// The infinite line through `a` and `b` (a line, xline or ray).
    Line { a: Vec2, b: Vec2 },
}

impl SnapCurve {
    /// Whether `p` lies on the drawn curve: always on a circle or a line, and only within the
    /// sweep on an arc. Tangent and perpendicular solutions on an arc's circle that fall off the
    /// arc are filtered out with this, so they never snap into the gap.
    pub fn contains(&self, p: Vec2) -> bool {
        match self {
            // A zero sweep is how a full circle is stored (see `fix_circle`): the whole circle.
            SnapCurve::Arc { center, radius, start, end } => {
                (*start - *end).abs() < 1e-12 || cadcraft_geom::Arc::new(*center, *radius, *start, *end).contains_angle(center.angle_to(p))
            }
            _ => true,
        }
    }
    /// Points on the curve whose tangent passes through `p` (a circle's or an arc's).
    fn tangents(&self, p: Vec2) -> Vec<Vec2> {
        match self {
            SnapCurve::Circle { center, radius } | SnapCurve::Arc { center, radius, .. } => {
                Circle::new(*center, *radius).tangent_points(p).into_iter().filter(|t| self.contains(*t)).collect()
            }
            SnapCurve::Line { .. } => Vec::new(),
        }
    }
    /// Points on the curve whose perpendicular passes through `p`; `picked` is where the curve
    /// was picked, kept when `p` is the center of a circle or arc (every radius is perpendicular).
    pub(crate) fn perpendiculars(&self, p: Vec2, picked: Vec2) -> Vec<Vec2> {
        match self {
            SnapCurve::Circle { center, radius } | SnapCurve::Arc { center, radius, .. } => {
                let u = (p - *center).normalized();
                if u == Vec2::ZERO {
                    // On an arc, the point within its sweep.
                    vec![match *self {
                        SnapCurve::Arc { center, radius, start, end } => cadcraft_geom::Arc::new(center, radius, start, end).closest(picked),
                        _ => Circle::new(*center, *radius).closest(picked),
                    }]
                } else {
                    [*center + u * *radius, *center - u * *radius].into_iter().filter(|q| self.contains(*q)).collect()
                }
            }
            SnapCurve::Line { a, b } => line_dir(*a, *b).map(|_| vec![cadcraft_geom::Line::new(*a, *b).project(p)]).unwrap_or_default(),
        }
    }
}

/// A deferred tangent ([`mode::TAN`]) or perpendicular ([`mode::PER`]) snap, picked while there
/// is no base point yet (the first point of a line). The real point depends on the other end of
/// the line, so it is resolved later with [`resolve_deferred`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Deferred {
    pub mode: u32,
    pub curve: SnapCurve,
    /// Where the curve was picked (the nearest point on it); chooses between solutions.
    pub at: Vec2,
}

/// The point on `curve` whose tangent has direction `dir`, picking the solution
/// nearest `hint`. Used to resolve a deferred TAN first point when the next point
/// is typed as `@distance<angle`.
pub fn tangent_point_in_direction(curve: &SnapCurve, dir: f64, hint: Vec2) -> Option<Vec2> {
    match curve {
        SnapCurve::Circle { center, radius } => {
            let n = dir + std::f64::consts::FRAC_PI_2;
            let c1 = *center + Vec2::new(n.cos(), n.sin()) * *radius;
            let c2 = *center - Vec2::new(n.cos(), n.sin()) * *radius;
            Some(if c1.dist(hint) < c2.dist(hint) { c1 } else { c2 })
        }
        SnapCurve::Arc { center, radius, start, end } => {
            let n = dir + std::f64::consts::FRAC_PI_2;
            let c1 = *center + Vec2::new(n.cos(), n.sin()) * *radius;
            let c2 = *center - Vec2::new(n.cos(), n.sin()) * *radius;
            let on = cadcraft_geom::Arc::new(*center, *radius, *start, *end);
            let ok = |c: Vec2| on.contains_angle(center.angle_to(c));
            let (c1, c2) = (ok(c1).then_some(c1), ok(c2).then_some(c2));
            match (c1, c2) {
                (Some(a), Some(b)) => Some(if a.dist(hint) < b.dist(hint) { a } else { b }),
                (a, b) => a.or(b),
            }
        }
        _ => None,
    }
}

/// One end of a line being solved: a known point or a deferred snap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineEnd {
    Point(Vec2),
    Deferred(Deferred),
}

fn name_of(m: u32) -> &'static str {
    mode::ALL.iter().find(|(b, _)| *b == m).map(|(_, n)| *n).unwrap_or("Snap")
}

fn prim_segments(p: &Prim) -> Vec<Segment> {
    match p {
        Prim::Seg(s) => vec![*s],
        Prim::Circle(c) => vec![Segment::Arc { arc: cadcraft_geom::Arc::new(c.center, c.radius, 0.0, 0.0), ccw: true }],
        Prim::Infinite { base, dir, .. } => vec![Segment::Line(cadcraft_geom::Line::new(*base - *dir * 1e7, *base + *dir * 1e7))],
        Prim::Ellipse(e) => {
            let mut pts = Vec::new();
            e.tessellate(e.major.len() * 1e-3, &mut pts);
            pts.windows(2).filter_map(|w| Some(Segment::Line(cadcraft_geom::Line::new(*w.first()?, *w.get(1)?)))).collect()
        }
        Prim::Spline(s) => {
            let pts = s.tessellate(1e-3);
            pts.windows(2).filter_map(|w| Some(Segment::Line(cadcraft_geom::Line::new(*w.first()?, *w.get(1)?)))).collect()
        }
        Prim::Fill(f) => {
            let n = f.len();
            (0..n).filter_map(|i| Some(Segment::Line(cadcraft_geom::Line::new(*f.get(i)?, *f.get((i + 1) % n)?)))).collect()
        }
        Prim::Point(_) => Vec::new(),
    }
}

/// Find the best object snap near `cursor` within `aperture` (world units).
///
/// Tangent and perpendicular snaps need the base point (the other end of the line). With no
/// base and `deferred` set (the prompt says it can resolve them, `Prompt.deferred`),
/// they snap as *deferred*: the hit carries the curve and is resolved once the other end is
/// known. With a base and `deferred` set, tangents to circles and circular arcs are deferred too
/// (CIRCLE's radius: the circle around the base that touches the curve, #1512); an elliptical arc
/// or a spline keeps its ordinary tangent from the base. Deferred hits only win
/// where no other snap does (they are as unspecific as Nearest).
pub fn osnap(d: &Drawing, space: &Space, cursor: Vec2, aperture: f64, osmode: u32, base: Option<Vec2>, deferred: bool) -> Option<SnapHit> {
    osnap_with_frozen(d, space, cursor, aperture, osmode, base, deferred, &[])
}

/// [`osnap`] skipping entities (and block leaves) on `frozen` layers in `space`.
#[allow(clippy::too_many_arguments)]
pub fn osnap_with_frozen(
    d: &Drawing,
    space: &Space,
    cursor: Vec2,
    aperture: f64,
    osmode: u32,
    base: Option<Vec2>,
    deferred: bool,
    frozen: &[String],
) -> Option<SnapHit> {
    if osmode == 0 || osmode & mode::OFF != 0 {
        return None;
    }
    let ix = crate::spatial::index(d, space);
    osnap_with_neighborhood(d, space, &ix, cursor, aperture, osmode, base, deferred, frozen).0
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn osnap_with(
    d: &Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<crate::spatial::SpatialIndex>>,
    cursor: Vec2,
    aperture: f64,
    osmode: u32,
    base: Option<Vec2>,
    deferred: bool,
) -> Option<SnapHit> {
    osnap_with_neighborhood(d, space, ix, cursor, aperture, osmode, base, deferred, &[]).0
}

/// Find the best object snap and retain the local-space primitives gathered for that query.
#[allow(clippy::too_many_arguments)]
pub(crate) fn osnap_with_neighborhood(
    d: &Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<crate::spatial::SpatialIndex>>,
    cursor: Vec2,
    aperture: f64,
    osmode: u32,
    base: Option<Vec2>,
    deferred: bool,
    frozen: &[String],
) -> (Option<SnapHit>, Option<Vec<Prim>>) {
    if osmode == 0 || osmode & mode::OFF != 0 || !cursor.is_finite() || !(aperture.is_finite() && aperture > 0.0) {
        return (None, None);
    }
    let (mut best, near_prims) = match osnap_in_with_prims(d, space, ix, cursor, aperture, osmode, base, deferred, frozen, None) {
        Some((hit, prims)) => (hit, Some(prims)),
        None => (None, None),
    };
    let views = viewport::near(d, space, cursor, aperture);
    if views.is_empty() {
        return (best.map(|(h, _)| h), near_prims);
    }
    let model = Space::Model;
    let model_ix = crate::spatial::index(d, &model);
    for view in views {
        let model_cursor = view.to_model(cursor);
        let model_aperture = aperture / view.scale;
        let model_base = base.map(|p| view.to_model(p));
        if !model_cursor.is_finite() || !(model_aperture.is_finite() && model_aperture > 0.0) || model_base.is_some_and(|p| !p.is_finite()) {
            continue;
        }
        let Some((cands, prims, src)) = collect_in(d, &model, &model_ix, model_cursor, model_aperture, osmode, &view.viewport.frozen_layers) else {
            continue;
        };
        let clip = Some(view.model_clip);
        // The rank was found in model units: paper units are model units times the scale.
        let project = |(h, r): (SnapHit, Rank)| Some((view.hit(h)?, Rank { score: r.score * view.scale, ..r }));
        let first = finish(cands.clone(), &prims, &src, model_cursor, model_aperture, osmode, model_base, deferred, clip);
        // The model clip is the box round the viewport as the model sees it, larger than the
        // viewport when it is twisted: a snap inside it can still fall off the viewport. Then the
        // best of the others that is on it, as Tab ranks them.
        let hit = first.and_then(|f| {
            project(f).or_else(|| {
                finish_all(cands, &prims, &src, model_cursor, model_aperture, osmode, model_base, deferred, clip).into_iter().find_map(project)
            })
        });
        if let Some((hit, rank)) = hit
            && best.as_ref().is_none_or(|(_, b)| rank.beats(b))
        {
            best = Some((hit, rank));
        }
    }
    (best.map(|(h, _)| h), near_prims)
}

/// How a hit ranks against the hits of another space (paper space, another viewport) and, for
/// Tab, against the other candidates: first the order [`finish`] tries them in (snap points, then
/// a perpendicular or tangent on the object under the cursor or a center found from its curve,
/// then deferred snaps, then Nearest), then its score within that tier, in the units of the cursor.
#[derive(Clone, Copy, Debug)]
struct Rank {
    tier: u8,
    score: f64,
}

impl Rank {
    fn cmp(&self, other: &Rank) -> std::cmp::Ordering {
        self.tier.cmp(&other.tier).then(self.score.total_cmp(&other.score))
    }

    fn beats(&self, other: &Rank) -> bool {
        self.cmp(other).is_lt()
    }
}

#[allow(clippy::too_many_arguments)]
fn osnap_in_with_prims(
    d: &Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<crate::spatial::SpatialIndex>>,
    cursor: Vec2,
    aperture: f64,
    osmode: u32,
    base: Option<Vec2>,
    deferred: bool,
    frozen: &[String],
    clip: Option<Bounds2>,
) -> Option<(Option<(SnapHit, Rank)>, Vec<Prim>)> {
    let (cands, near_prims, src) = collect_in(d, space, ix, cursor, aperture, osmode, frozen)?;
    let hit = finish(cands, &near_prims, &src, cursor, aperture, osmode, base, deferred, clip);
    Some((hit, near_prims))
}

/// Every snap of `osmode` under the aperture round `cursor`, best first: Tab cycles through
/// these. Each mode's points of every object nearby, the intersections, perpendicular and
/// tangent points from `base`, the centers found from their curves, the deferred snaps and the
/// nearest point of each object, ranked as [`osnap`] ranks them, without repeats and at most
/// [`MAX_CYCLE`]; in viewports too, as [`osnap`] snaps.
pub fn osnap_all(d: &Drawing, space: &Space, cursor: Vec2, aperture: f64, osmode: u32, base: Option<Vec2>, deferred: bool) -> Vec<SnapHit> {
    osnap_all_with_frozen(d, space, cursor, aperture, osmode, base, deferred, &[])
}

/// [`osnap_all`] skipping entities (and block leaves) on `frozen` layers in `space`.
#[allow(clippy::too_many_arguments)]
pub fn osnap_all_with_frozen(
    d: &Drawing,
    space: &Space,
    cursor: Vec2,
    aperture: f64,
    osmode: u32,
    base: Option<Vec2>,
    deferred: bool,
    frozen: &[String],
) -> Vec<SnapHit> {
    if osmode == 0
        || osmode & mode::OFF != 0
        || !cursor.is_finite()
        || !(aperture.is_finite() && aperture > 0.0)
        || base.is_some_and(|b| !b.is_finite())
    {
        return Vec::new();
    }
    let ix = crate::spatial::index(d, space);
    let mut out: Vec<(SnapHit, Rank)> = Vec::new();
    if let Some((cands, prims, src)) = collect_in(d, space, &ix, cursor, aperture, osmode, frozen) {
        out = finish_all(cands, &prims, &src, cursor, aperture, osmode, base, deferred, None);
    }
    let model = Space::Model;
    let views = viewport::near(d, space, cursor, aperture);
    if !views.is_empty() {
        let model_ix = crate::spatial::index(d, &model);
        for view in views {
            let (mc, ma, mb) = (view.to_model(cursor), aperture / view.scale, base.map(|p| view.to_model(p)));
            if !mc.is_finite() || !(ma.is_finite() && ma > 0.0) || mb.is_some_and(|p| !p.is_finite()) {
                continue;
            }
            let Some((cands, prims, src)) = collect_in(d, &model, &model_ix, mc, ma, osmode, &view.viewport.frozen_layers) else { continue };
            // The rank was found in model units: paper units are model units times the scale.
            out.extend(
                finish_all(cands, &prims, &src, mc, ma, osmode, mb, deferred, Some(view.model_clip))
                    .into_iter()
                    .filter_map(|(h, r)| Some((view.hit(h)?, Rank { score: r.score * view.scale, ..r }))),
            );
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    let mut unique: Vec<SnapHit> = Vec::with_capacity(out.len().min(MAX_CYCLE));
    for (h, _) in out {
        if unique.len() >= MAX_CYCLE {
            break;
        }
        if !unique.iter().any(|u| u.same(&h, aperture)) {
            unique.push(h);
        }
    }
    unique
}

/// Most subdivision nodes the exact spline intersections of one snap go through, over all pairs of
/// objects near the cursor; the pairs after that meet by their chords.
const MAX_SPLINE_WORK: usize = 1 << 16;

/// Most snaps [`osnap_all`] offers.
const MAX_CYCLE: usize = 256;

/// The candidate snap points near `cursor` (each with its mode) and the primitives near it:
/// [`gather_in`]'s, plus the intersections between those primitives, and what each lies on.
#[allow(clippy::too_many_arguments)]
fn collect_in(
    d: &Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<crate::spatial::SpatialIndex>>,
    cursor: Vec2,
    aperture: f64,
    osmode: u32,
    frozen: &[String],
) -> Option<(Vec<(u32, Vec2)>, Vec<Prim>, Sources)> {
    let (mut cands, near_prims, mut src) = gather_in(d, space, ix, cursor, aperture, osmode, frozen, None)?;
    // Intersections between nearby primitives; Apparent Intersection also where their extensions
    // meet (lines extended, arcs as full circles: in 2D, the "apparent" crossing of objects
    // that don't reach each other).
    if osmode & (mode::INT | mode::APP) != 0 {
        let mut segs: Vec<Vec<Segment>> = near_prims.iter().take(200).map(prim_segments).collect();
        // One object alone meets nothing.
        let prepared_splines: Vec<Option<cadcraft_geom::PreparedSpline>> = near_prims
            .iter()
            .take(if near_prims.len() > 1 { 200 } else { 0 })
            .map(|p| match p {
                Prim::Spline(sp) => cadcraft_geom::PreparedSpline::new(sp),
                _ => None,
            })
            .collect();
        let mut work = MAX_SPLINE_WORK;
        let probe = finite_intersection_probe(cursor, aperture);
        for (i, segments) in segs.iter_mut().enumerate() {
            let preserves_app = osmode & mode::APP != 0 && near_prims.get(i).is_some_and(extendable);
            if !preserves_app {
                segments.retain(|segment| segment_may_intersect_probe(segment, probe.as_ref()));
            }
        }
        let real = if osmode & mode::INT != 0 { mode::INT } else { mode::APP };
        for i in 0..segs.len() {
            for j in i + 1..segs.len() {
                let exact_match = match (
                    prepared_splines.get(i).and_then(Option::as_ref),
                    prepared_splines.get(j).and_then(Option::as_ref),
                    near_prims.get(i),
                    near_prims.get(j),
                ) {
                    (Some(pi), Some(pj), _, _) => Some((pi, None::<&Prim>, Some(pj))),
                    (Some(pi), None, _, Some(pj_prim)) => Some((pi, Some(pj_prim), None)),
                    (None, Some(pj), Some(pi_prim), _) => Some((pj, Some(pi_prim), None)),
                    _ => None,
                };
                if let Some((prep, other_prim, other_prep)) = exact_match
                    && let Some(hits) = exact_spline_hits(prep, other_prim, other_prep, false, probe, &mut work)
                {
                    for x in hits {
                        if x.dist(cursor) <= aperture {
                            cands.push((real, x));
                            src.cands.push(src.prims.get(i).copied().flatten());
                        }
                    }
                    if osmode & mode::APP != 0
                        && other_prim.is_some_and(extendable)
                        && let Some(app_hits) = exact_spline_hits(prep, other_prim, other_prep, true, probe, &mut work)
                    {
                        for x in app_hits {
                            if x.is_finite() && x.dist(cursor) <= aperture {
                                cands.push((mode::APP, x));
                                src.cands.push(src.prims.get(i).copied().flatten());
                            }
                        }
                    }
                    continue;
                }
                // Extending a tessellated ellipse or spline chord means nothing.
                let extend = osmode & mode::APP != 0 && [i, j].iter().all(|k| near_prims.get(*k).is_some_and(extendable));
                for a in segs.get(i).into_iter().flatten() {
                    for b in segs.get(j).into_iter().flatten() {
                        for x in intersect_ext(&fix_circle(a), &fix_circle(b), false) {
                            if x.dist(cursor) <= aperture {
                                cands.push((real, x));
                                src.cands.push(src.prims.get(i).copied().flatten());
                            }
                        }
                        if extend {
                            for x in intersect_ext(a, b, true) {
                                if x.is_finite() && x.dist(cursor) <= aperture {
                                    cands.push((mode::APP, x));
                                    src.cands.push(src.prims.get(i).copied().flatten());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    Some((cands, near_prims, src))
}

fn finite_intersection_probe(cursor: Vec2, aperture: f64) -> Option<Bounds2> {
    if !(cursor.is_finite() && aperture.is_finite() && aperture > 0.0) {
        return None;
    }
    let probe = Bounds2::new(cursor, cursor).expand(aperture);
    if !finite_bounds(&probe) {
        return None;
    }
    // The finite line intersection accepts a 1e-9 parameter slack; retain that slack in the broad phase.
    let scale = cursor.x.abs().max(cursor.y.abs()).max(aperture).max(1.0);
    let padded = probe.expand(EPS * scale);
    finite_bounds(&padded).then_some(padded)
}

fn segment_may_intersect_probe(segment: &Segment, probe: Option<&Bounds2>) -> bool {
    let Some(probe) = probe else { return true };
    let bounds = segment.bounds();
    if !finite_bounds(&bounds) {
        return true;
    }
    let width = bounds.width();
    let height = bounds.height();
    if !(width.is_finite() && height.is_finite()) {
        return true;
    }
    let scale = bounds.min.x.abs().max(bounds.min.y.abs()).max(bounds.max.x.abs()).max(bounds.max.y.abs()).max(width).max(height).max(1.0);
    let padded = bounds.expand(EPS * scale);
    !finite_bounds(&padded) || padded.intersects(probe)
}

fn finite_bounds(bounds: &Bounds2) -> bool {
    !bounds.is_empty() && bounds.min.is_finite() && bounds.max.is_finite()
}

/// Whether a primitive has a meaningful extension (a line, an arc, a circle, an xline or ray).
pub(crate) fn extendable(p: &Prim) -> bool {
    matches!(p, Prim::Seg(_) | Prim::Circle(_) | Prim::Infinite { .. })
}

/// The entity each gathered candidate and nearby primitive comes from (parallel to them).
#[derive(Default)]
pub(crate) struct Sources {
    cands: Vec<Option<SnapSource>>,
    prims: Vec<Option<SnapSource>>,
}

/// What the nearby primitive `i` lies on.
fn prim_source(src: &Sources, i: usize) -> Option<SnapSource> {
    src.prims.get(i).copied().flatten()
}

/// What each candidate lies on: the `n` gathered candidates' sources, then the object of each
/// point found from the base point.
fn candidate_sources(n: usize, src: &Sources, from_base: &[FromBase]) -> Vec<Option<SnapSource>> {
    let mut out: Vec<Option<SnapSource>> = (0..n).map(|i| src.cands.get(i).copied().flatten()).collect();
    out.extend(from_base.iter().map(|f| prim_source(src, f.prim)));
    out
}

/// The point nearest `cursor` within `aperture` on the visible objects of `space` other than
/// `skip` (and on the objects inside block references), with the object's direction there (a unit
/// vector; a circle's or arc's runs counterclockwise): what an alignment grip aligns a dynamic
/// block reference with. Objects on the layers `frozen` in the active viewport aren't drawn there,
/// so they are passed over.
pub(crate) fn nearest_with_direction(
    d: &Drawing,
    space: &Space,
    cursor: Vec2,
    aperture: f64,
    frozen: &[String],
    skip: Handle,
) -> Option<(Vec2, Vec2)> {
    let ix = crate::spatial::index(d, space);
    let (_, prims, _) = gather_in(d, space, &ix, cursor, aperture, 0, frozen, Some(skip))?;
    let mut best: Option<(f64, Vec2, Vec2)> = None;
    let mut consider = |at: Vec2, dir: Vec2| {
        let dd = at.dist(cursor);
        if at.is_finite() && dir.len() > 1e-12 && dir.is_finite() && dd <= aperture && best.is_none_or(|(bd, _, _)| dd < bd) {
            best = Some((dd, at, dir * (1.0 / dir.len())));
        }
    };
    for p in prims.iter().take(2000) {
        if let Prim::Circle(c) = p {
            let at = c.closest(cursor);
            consider(at, (at - c.center).perp());
            continue;
        }
        if let Prim::Infinite { base, dir, ray } = p {
            let len = dir.len();
            if len > 1e-12 {
                let u = *dir * (1.0 / len);
                // A ray runs one way from its base: behind it, its base is the nearest point.
                let t = (cursor - *base).dot(u);
                consider(*base + u * if *ray { t.max(0.0) } else { t }, u);
            }
            continue;
        }
        for seg in prim_segments(p) {
            let seg = fix_circle(&seg);
            let at = seg.closest(cursor);
            match seg {
                Segment::Line(l) => consider(at, l.b - l.a),
                Segment::Arc { arc, .. } => consider(at, (at - arc.center).perp()),
            }
        }
    }
    best.map(|(_, at, dir)| (at, dir))
}

/// The snap candidates of `osmode` and the primitives within `aperture` of `cursor`; `None`
/// when the drawing can't be searched.
#[allow(clippy::too_many_arguments)]
pub(crate) fn gather_in(
    d: &Drawing,
    space: &Space,
    ix: &Option<std::sync::Arc<crate::spatial::SpatialIndex>>,
    cursor: Vec2,
    aperture: f64,
    osmode: u32,
    frozen: &[String],
    skip: Option<Handle>,
) -> Option<(Vec<(u32, Vec2)>, Vec<Prim>, Sources)> {
    let probe = Bounds2::new(cursor, cursor).expand(aperture);
    let mut cands: Vec<(u32, Vec2)> = Vec::new();
    let mut near_prims: Vec<Prim> = Vec::new();
    let mut src = Sources::default();
    let mut count = 0usize;
    let mut budget = Budget::new(MAX_BLOCK_LEAVES);
    let shown = crate::select::Shown::new(d, frozen);
    for (e, known) in crate::select::candidates(d, space, ix, &probe.expand(aperture), true, false)? {
        let on = d.is_visible(e);
        if crate::select::is_sheet_viewport(space, e)
            || frozen.iter().any(|l| l.eq_ignore_ascii_case(&e.common.layer))
            || Some(e.handle) == skip
            || !(on || matches!(e.kind, EntityKind::Insert(_)))
        {
            continue;
        }
        let inf = crate::select::is_infinite(e);
        if !inf && !crate::select::bounds_of(d, e, known).expand(aperture).intersects(&probe) {
            continue;
        }
        if !on && !shown.shows(e) {
            continue;
        }
        // A blank MTEXT frame covering the cursor is for picking: it neither uses up the candidate
        // limit nor the intersection slots unless its drawn geometry is in reach, or INS is on and an
        // insertion point is within the aperture.
        if !inf && crate::select::blank_frame_only(d, e, &probe, cursor, aperture, osmode & mode::INS != 0) {
            continue;
        }
        count += 1;
        if count > 2000 {
            break;
        }
        if osmode & mode::INS != 0 {
            match &e.kind {
                EntityKind::Text(t) => cands.push((mode::INS, t.justify_point())),
                EntityKind::MText(t) => cands.push((mode::INS, t.insert.xy())),
                EntityKind::Tolerance(t) => cands.push((mode::INS, t.insert.xy())),
                EntityKind::Insert(i) => {
                    cands.push((mode::INS, i.insert.xy()));
                    if !i.attribs.is_empty() {
                        let definitions = crate::select::attribute_definitions(d.block(&i.block));
                        let attmode = d.header.i64("ATTMODE", 1);
                        let drawn =
                            |a: &&cadcraft_doc::Attrib| crate::select::attribute_drawn(d, a, &definitions, (&e.common.layer, "0"), attmode, frozen);
                        cands.extend(i.attribs.iter().filter(drawn).map(|a| (mode::INS, a.text.justify_point())));
                    }
                }
                EntityKind::AttDef(a) => cands.push((mode::INS, a.text.justify_point())),
                // A multileader: its text's insertion point, or its block content's.
                // select.rs blank_snap_points must offer the same points.
                EntityKind::MLeader(m) => {
                    cands.extend(m.text.iter().map(|t| (mode::INS, t.insert.xy())));
                    cands.extend(m.block.iter().map(|b| (mode::INS, b.insert.xy())));
                }
                _ => {}
            }
        }
        let own = Some(SnapSource { handle: e.handle, leaf: None });
        let mut sink = Sink { osmode, aperture, probe, cands: &mut cands, near: &mut near_prims };
        // A record kept as read snaps to its graphics one by one, below.
        if !matches!(e.kind, EntityKind::Unknown(_)) {
            sink.object(&e.kind, None);
        }
        // A block reference snaps to the objects inside it, placed by its transform; each snap
        // remembers the object it came from, whose Z it takes.
        if let EntityKind::Insert(ins) = &e.kind {
            let z = plan_z(&e.common, ins, (0.0, 1.0));
            leaves_with_sources(d, e, ins, z, &mut budget, frozen, &mut sink, &mut src);
        }
        if let EntityKind::Dimension(dm) = &e.kind {
            sink.dimension(d, &e.common.layer, dm, &mut budget, frozen);
        }
        // A proxy snaps to what its graphics draw, and a dimension kept as read to the objects of
        // the block it draws through a reference in them (#3438).
        if let EntityKind::Unknown(u) = &e.kind {
            let f = &mut |be: &Entity, m: &Mat3, z, _: LeafView<'_>| leaf_with_source(be, m, z, e.handle, &mut sink, &mut src);
            graphics_leaves(d, u, &e.common.layer, &Mat3::IDENTITY, Some((0.0, 1.0)), 0, &mut budget, Inside::snapped(frozen), f);
        }
        src.cands.resize(cands.len(), own);
        src.prims.resize(near_prims.len(), own);
    }
    Some((cands, near_prims, src))
}

/// The snaps on the objects inside the block reference `ins` of the drawing's object `e`
/// (`z`: how it maps its block's Z, [`plan_z`]), each remembering the object it came from.
#[allow(clippy::too_many_arguments)]
fn leaves_with_sources(
    d: &Drawing,
    e: &Entity,
    ins: &Insert,
    z: Option<(f64, f64)>,
    budget: &mut Budget,
    frozen: &[String],
    sink: &mut Sink<'_>,
    src: &mut Sources,
) {
    block_leaves(d, ins, &e.common.layer, &Mat3::IDENTITY, z, 0, budget, Inside::snapped(frozen), &mut |be, m, z, _| {
        leaf_with_source(be, m, z, e.handle, sink, src)
    });
}

/// The snaps on `be`, an object drawn inside the drawing's object `handle` and placed by `m` and
/// `z`, each remembering it.
fn leaf_with_source(be: &Entity, m: &Mat3, z: Option<(f64, f64)>, handle: Handle, sink: &mut Sink<'_>, src: &mut Sources) {
    let own = Some(SnapSource { handle, leaf: None });
    let (c0, p0) = (sink.cands.len(), sink.near.len());
    sink.object(&be.kind, Some(m));
    let leaf = z.zip(m.inverse()).map(|((z0, zs), to_block)| BlockLeaf { handle: be.handle, to_block, z0, zs });
    let from = Some(SnapSource { handle, leaf });
    src.cands.resize(c0, own);
    src.cands.resize(sink.cands.len(), from);
    src.prims.resize(p0, own);
    src.prims.resize(sink.near.len(), from);
}

/// Picks the best of the gathered candidates, adding the base-dependent and deferred snaps, with
/// its [`Rank`].
///
/// In order of preference (the rank's tier):
/// 0. the snap point within `aperture` of the cursor that scores best (see [`snap_score`]),
///    perpendicular and tangent points from the base point included;
/// 1. with a base point, a perpendicular or tangent on an object that passes within `aperture`,
///    wherever its point lies (see [`from_base_on_objects`]), or the center of a circle, arc or
///    ellipse under the cursor (see [`curve_centers`]): the object nearest the cursor;
/// 2. a deferred perpendicular or tangent (no base point yet);
/// 3. Nearest.
///
/// [`finish_all`] keeps every candidate in this order, for Tab.
#[allow(clippy::too_many_arguments)]
fn finish(
    mut cands: Vec<(u32, Vec2)>,
    near_prims: &[Prim],
    src: &Sources,
    cursor: Vec2,
    aperture: f64,
    osmode: u32,
    base: Option<Vec2>,
    deferred: bool,
    clip: Option<Bounds2>,
) -> Option<(SnapHit, Rank)> {
    let from_base = base_snaps(near_prims, osmode, base, cursor, deferred);
    let sources = candidate_sources(cands.len(), src, &from_base);
    cands.extend(from_base.iter().map(|f| (f.mode, f.point)));
    let visible = |p: Vec2| p.is_finite() && clip.is_none_or(|c| c.contains(p));
    // Prefer more specific modes when nearly equidistant.
    let best = cands
        .iter()
        .zip(&sources)
        .filter(|((_, p), _)| visible(*p) && p.dist(cursor) <= aperture)
        .map(|((m, p), from)| (snap_score(*m, *p, cursor, aperture), *m, *p, *from))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((score, m, p, from)) = best {
        return Some((SnapHit { source: from, ..SnapHit::plain(m, p) }, Rank { tier: 0, score }));
    }
    // A perpendicular or tangent on the object under the cursor, or the center found from its
    // curve, only when no snap point is in the aperture: the Midpoint or Quadrant under the cursor
    // wins over the center of the same curve, as in AutoCAD. Of the two, the object nearer the
    // cursor; on a tie (the same curve), the perpendicular or tangent.
    let on_object = from_base_on_objects(&from_base, near_prims, &src.prims, cursor, aperture, visible)
        .into_iter()
        .min_by(|a, b| a.1.score.total_cmp(&b.1.score).then(a.2.total_cmp(&b.2)))
        .map(|(h, r, _)| (h, r));
    let center = curve_centers(near_prims, cursor, aperture, osmode)
        .into_iter()
        .filter(|(_, c, _)| visible(*c))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(score, c, i)| (SnapHit { source: prim_source(src, i), ..SnapHit::plain(mode::CEN, c) }, Rank { tier: 1, score }));
    match (on_object, center) {
        (Some(o), Some(c)) => return Some(if c.1.beats(&o.1) { c } else { o }),
        (Some(h), None) | (None, Some(h)) => return Some(h),
        (None, None) => {}
    }
    // With a base, perpendiculars are resolved from it above; only tangents are left to defer.
    let deferrable = if base.is_some() { osmode & mode::TAN } else { osmode };
    if deferred && let Some(h) = deferred_hit(near_prims, &src.prims, cursor, aperture, deferrable, clip) {
        let score = h.point.dist(cursor);
        return Some((h, Rank { tier: 2, score }));
    }
    if osmode & mode::NEA != 0 {
        // The closest point of all nearby objects, whatever their drawing order.
        let nb = near_prims
            .iter()
            .enumerate()
            .filter_map(|(i, p)| nearest_point(p, cursor, aperture, &visible).map(|(score, q)| (score, q, i)))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((score, p, i)) = nb {
            return Some((SnapHit { source: prim_source(src, i), ..SnapHit::plain(mode::NEA, p) }, Rank { tier: 3, score }));
        }
    }
    None
}

/// [`finish`], keeping every candidate with its [`Rank`], in the order [`finish`] prefers them:
/// the snap points best first, then the perpendiculars and tangents on the objects under the
/// cursor and the centers found from their curves, then the deferred snaps, then the nearest point
/// of each object nearby.
#[allow(clippy::too_many_arguments)]
fn finish_all(
    mut cands: Vec<(u32, Vec2)>,
    near_prims: &[Prim],
    src: &Sources,
    cursor: Vec2,
    aperture: f64,
    osmode: u32,
    base: Option<Vec2>,
    deferred: bool,
    clip: Option<Bounds2>,
) -> Vec<(SnapHit, Rank)> {
    let from_base = base_snaps(near_prims, osmode, base, cursor, deferred);
    let sources = candidate_sources(cands.len(), src, &from_base);
    cands.extend(from_base.iter().map(|f| (f.mode, f.point)));
    let visible = |p: Vec2| p.is_finite() && clip.is_none_or(|c| c.contains(p));
    let mut out: Vec<(SnapHit, Rank)> = cands
        .iter()
        .zip(&sources)
        .filter(|((_, p), _)| visible(*p) && p.dist(cursor) <= aperture)
        .map(|((m, p), from)| (SnapHit { source: *from, ..SnapHit::plain(*m, *p) }, Rank { tier: 0, score: snap_score(*m, *p, cursor, aperture) }))
        .collect();
    // Of several points on one object (a circle's two tangents), the one nearer the cursor first,
    // as `finish` picks it; the sort below is stable.
    let mut on_object = from_base_on_objects(&from_base, near_prims, &src.prims, cursor, aperture, visible);
    on_object.sort_by(|a, b| a.1.score.total_cmp(&b.1.score).then(a.2.total_cmp(&b.2)));
    out.extend(on_object.into_iter().map(|(h, r, _)| (h, r)));
    out.extend(
        curve_centers(near_prims, cursor, aperture, osmode)
            .into_iter()
            .filter(|(_, c, _)| visible(*c))
            .map(|(score, c, i)| (SnapHit { source: prim_source(src, i), ..SnapHit::plain(mode::CEN, c) }, Rank { tier: 1, score })),
    );
    let deferrable = if base.is_some() { osmode & mode::TAN } else { osmode };
    if deferred {
        let hits = deferred_hits(near_prims, &src.prims, cursor, aperture, deferrable, clip);
        out.extend(hits.into_iter().map(|h| (h, Rank { tier: 2, score: h.point.dist(cursor) })));
    }
    if osmode & mode::NEA != 0 {
        let near = near_prims.iter().enumerate().filter_map(|(i, p)| nearest_point(p, cursor, aperture, &visible).map(|(score, q)| (score, q, i)));
        out.extend(near.map(|(score, p, i)| (SnapHit { source: prim_source(src, i), ..SnapHit::plain(mode::NEA, p) }, Rank { tier: 3, score })));
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// The point of `p` closest to `cursor` among its visible points within `aperture`, with its
/// distance: each segment's closest point is checked before the closest is chosen, so a curve
/// whose closest point is clipped away (outside a viewport) still offers the visible one.
fn nearest_point(p: &Prim, cursor: Vec2, aperture: f64, visible: &impl Fn(Vec2) -> bool) -> Option<(f64, Vec2)> {
    if let Prim::Spline(s) = p
        && let Some(c) = s.closest(cursor)
    {
        let dd = c.dist(cursor);
        if visible(c) && dd <= aperture {
            return Some((dd, c));
        }
    }
    let mut nb: Option<(f64, Vec2)> = None;
    let mut consider = |c: Vec2| {
        let dd = c.dist(cursor);
        if visible(c) && dd <= aperture && nb.is_none_or(|(bd, _)| dd < bd) {
            nb = Some((dd, c));
        }
    };
    for s in prim_segments(p) {
        consider(fix_circle(&s).closest(cursor));
    }
    if let Prim::Circle(c) = p {
        consider(c.closest(cursor));
    }
    nb
}

/// Where the spline `prep` meets the other object, or `None` for the caller to try their chords: the
/// other object has no exact answer, or the `work` of this snap is used up.
fn exact_spline_hits(
    prep: &cadcraft_geom::PreparedSpline,
    other_prim: Option<&Prim>,
    other_prep: Option<&cadcraft_geom::PreparedSpline>,
    extend_other: bool,
    probe: Option<Bounds2>,
    work: &mut usize,
) -> Option<Vec<Vec2>> {
    // Used up: don't sort and compare the spans of the pairs left only to drop the result.
    if *work == 0 {
        return None;
    }
    if let Some(other_sp) = other_prep {
        let hits = prep.intersect_spline_in_box(other_sp, probe, work).into_iter().map(|(_, _, p)| p).collect();
        return (*work > 0).then_some(hits);
    }
    let other = other_prim?;
    let hits = match other {
        Prim::Seg(s) => {
            let fs = fix_circle(s);
            if extend_other {
                match &fs {
                    Segment::Line(l) => prep.intersect_line_in_box(l, true, probe, work).into_iter().map(|(_, p)| p).collect(),
                    Segment::Arc { arc, .. } => {
                        prep.intersect_circle_in_box(&Circle::new(arc.center, arc.radius), probe, work).into_iter().map(|(_, p)| p).collect()
                    }
                }
            } else {
                prep.intersect_segment_in_box(&fs, probe, work).into_iter().map(|(_, p)| p).collect()
            }
        }
        Prim::Circle(c) => prep.intersect_circle_in_box(c, probe, work).into_iter().map(|(_, p)| p).collect(),
        Prim::Infinite { base, dir, ray } => {
            prep.intersect_ray_line_in_box(*base, *dir, !*ray || extend_other, probe, work).into_iter().map(|(_, p)| p).collect()
        }
        Prim::Spline(_) | Prim::Ellipse(_) | Prim::Fill(_) | Prim::Point(_) => return None,
    };
    (*work > 0).then_some(hits)
}

/// The perpendicular and tangent points from the base point `base` (none without one), each
/// with the index in `near_prims` of the object it lies on. At a `deferred` prompt the tangents to
/// circles and arcs are left out: the prompt resolves them itself (CIRCLE's radius, #1512).
fn base_snaps(near_prims: &[Prim], osmode: u32, base: Option<Vec2>, cursor: Vec2, deferred: bool) -> Vec<FromBase> {
    let mut from_base: Vec<FromBase> = Vec::new();
    let Some(bp) = base else { return from_base };
    for (prim, p) in near_prims.iter().enumerate() {
        let mut found = |mode: u32, points: Vec<Vec2>| from_base.extend(points.into_iter().map(|point| FromBase { mode, point, prim }));
        if osmode & mode::PER != 0 {
            let pts = match p {
                Prim::Seg(Segment::Line(l)) => vec![l.project(bp)],
                // Both antipodes, filtered to the arc's sweep: a perpendicular in the gap is
                // not offered, and the far side is still found. From the centre, the point of
                // the arc under the cursor.
                Prim::Seg(Segment::Arc { arc, .. }) => {
                    SnapCurve::Arc { center: arc.center, radius: arc.radius, start: arc.start, end: arc.end }.perpendiculars(bp, cursor)
                }
                // Both antipodes too, so a pick on the far side of the circle snaps there
                // rather than across it. From the centre every point is perpendicular: the
                // one under the cursor.
                Prim::Circle(c) => SnapCurve::Circle { center: c.center, radius: c.radius }.perpendiculars(bp, cursor),
                Prim::Infinite { base: b0, dir, .. } => vec![*b0 + *dir * (bp - *b0).dot(*dir)],
                Prim::Ellipse(e) => curves::ellipse_perpendiculars(e, bp),
                Prim::Spline(s) => curves::spline_perpendiculars(s, bp),
                _ => Vec::new(),
            };
            found(mode::PER, pts);
        }
        if osmode & mode::TAN != 0 {
            let pts = match p {
                // A deferred prompt resolves tangents to circles and arcs itself.
                Prim::Seg(Segment::Arc { .. }) | Prim::Circle(_) if deferred => Vec::new(),
                // Only the tangent points that lie on the arc itself (not its circle).
                Prim::Seg(Segment::Arc { arc, .. }) => Circle::new(arc.center, arc.radius)
                    .tangent_points(bp)
                    .into_iter()
                    .filter(|t| arc.contains_angle(arc.center.angle_to(*t)))
                    .collect(),
                Prim::Circle(c) => c.tangent_points(bp),
                Prim::Ellipse(e) => curves::ellipse_tangents(e, bp),
                Prim::Spline(s) => curves::spline_tangents(s, bp),
                _ => Vec::new(),
            };
            found(mode::TAN, pts);
        }
    }
    from_base
}

/// Center, as in AutoCAD: with the cursor over a circle, an arc (also a polyline's) or an
/// ellipse, the running Center snap finds its center however far away it is. Each center comes
/// with how far the curve is from `cursor` (its score); [`finish`] tries them only when no snap
/// point is in the aperture. Empty unless Center is among `osmode`.
fn curve_centers(prims: &[Prim], cursor: Vec2, aperture: f64, osmode: u32) -> Vec<(f64, Vec2, usize)> {
    let mut out = Vec::new();
    if osmode & mode::CEN == 0 {
        return out;
    }
    // The work limit counts the curves only, so straight segments before them can't hide them.
    let curves = prims.iter().enumerate().filter_map(|(i, p)| match p {
        Prim::Circle(c) => Some((c.center, c.closest(cursor), i)),
        Prim::Seg(s @ Segment::Arc { arc, .. }) => Some((arc.center, fix_circle(s).closest(cursor), i)),
        Prim::Ellipse(e) => Some((e.center, e.closest(cursor), i)),
        _ => None,
    });
    for (center, on, i) in curves.take(2000) {
        let d = on.dist(cursor);
        if center.is_finite() && d.is_finite() && d <= aperture {
            out.push((d, center, i));
        }
    }
    out
}

/// Prefer more specific modes when nearly equidistant.
fn snap_score(mode: u32, point: Vec2, cursor: Vec2, aperture: f64) -> f64 {
    point.dist(cursor) - if mode == mode::INT || mode == mode::END { aperture * 0.15 } else { 0.0 }
}

/// A perpendicular ([`mode::PER`]) or tangent ([`mode::TAN`]) point found from the base point,
/// with the index in `near_prims` of the object it lies on.
struct FromBase {
    mode: u32,
    point: Vec2,
    prim: usize,
}

/// The perpendiculars and tangents from the base point on the objects that pass within
/// `aperture` of the cursor, wherever the foot or tangent point lies (#2800), each with its
/// [`Rank`] (tier 1, scored by the cursor's distance to the object) and its distance to the cursor.
///
/// These snaps name an object, not a spot on it: you can't know in advance where the foot of a
/// perpendicular will be, so, as in AutoCAD, hovering anywhere over the object finds it and the
/// point jumps there. [`finish`] asks for this only when no snap point lies within the aperture,
/// so an endpoint, midpoint or intersection under the cursor still wins.
///
/// [`finish`] takes the object nearest the cursor; of several points on it (an arc's two
/// antipodes, a circle's two tangents), the one nearest the cursor.
fn from_base_on_objects(
    found: &[FromBase],
    near_prims: &[Prim],
    sources: &[Option<SnapSource>],
    cursor: Vec2,
    aperture: f64,
    visible: impl Fn(Vec2) -> bool,
) -> Vec<(SnapHit, Rank, f64)> {
    let mut out = Vec::new();
    if found.is_empty() {
        return out;
    }
    // `near_prims` holds every object whose box comes near the cursor, so the true distance is
    // checked here. It is measured once per object, and only for objects with a point to offer:
    // an ellipse or a spline is measured on its tessellation.
    let mut reach: Vec<Option<f64>> = vec![None; near_prims.len()];
    for f in found.iter().filter(|f| visible(f.point)) {
        let Some(slot) = reach.get_mut(f.prim) else { continue };
        let to_object = *slot.get_or_insert_with(|| near_prims.get(f.prim).map_or(f64::INFINITY, |p| distance_to_prim(p, cursor)));
        // A NaN distance (from a degenerate object) never qualifies.
        if to_object.is_nan() || to_object > aperture {
            continue;
        }
        let source = sources.get(f.prim).copied().flatten();
        out.push((SnapHit { source, ..SnapHit::plain(f.mode, f.point) }, Rank { tier: 1, score: to_object }, f.point.dist(cursor)));
    }
    out
}

/// The distance from `cursor` to the nearest point of `p`, measured as Nearest measures it.
fn distance_to_prim(p: &Prim, cursor: Vec2) -> f64 {
    // A ray runs one way from its start (an xline both ways, as its segment does).
    if let Prim::Infinite { base, dir, ray: true } = p {
        return (*base + *dir * (cursor - *base).dot(*dir).max(0.0)).dist(cursor);
    }
    prim_segments(p).iter().map(|s| fix_circle(s).closest(cursor).dist(cursor)).fold(f64::INFINITY, f64::min)
}

/// Upper bound on the block-reference objects one snap query, or one look for TRIM and EXTEND
/// edges, looks at (hostile files).
pub(crate) const MAX_BLOCK_LEAVES: usize = 20_000;

/// How many objects inside block references a walk may still go through. Those reached through a
/// reference on a layer that is off have a count of their own, so a floor plan's furniture,
/// turned off, takes none of the walk from what is on.
pub(crate) struct Budget {
    left: usize,
    /// The count not in use: of the references on layers that are off, and inside one of them
    /// (`off`) of the others.
    aside: usize,
    off: bool,
}

impl Budget {
    pub(crate) fn new(objects: usize) -> Self {
        Budget { left: objects, aside: objects, off: false }
    }
    /// Whether a count has run out, so that objects may have been passed over.
    pub(crate) fn spent(&self) -> bool {
        self.left == 0 || self.aside == 0
    }
    /// Takes `n` objects from the count in use, or all it has left when they are fewer; whether
    /// they were there.
    fn take(&mut self, n: usize) -> bool {
        let enough = n <= self.left;
        self.left = self.left.saturating_sub(n);
        enough
    }
    /// Does `walk` inside a reference on a layer that is off, on the count of those.
    fn inside_off(&mut self, walk: impl FnOnce(&mut Self)) {
        std::mem::swap(&mut self.left, &mut self.aside);
        self.off = true;
        walk(self);
        self.off = false;
        std::mem::swap(&mut self.left, &mut self.aside);
    }
}

/// Collects snap candidates and the primitives near the cursor.
struct Sink<'a> {
    osmode: u32,
    aperture: f64,
    probe: Bounds2,
    cands: &'a mut Vec<(u32, Vec2)>,
    near: &'a mut Vec<Prim>,
}

impl Sink<'_> {
    /// The snap points of one object; `xf` places an object from inside a block reference
    /// (whose primitives far from the cursor are skipped).
    fn object(&mut self, kind: &EntityKind, xf: Option<&Mat3>) {
        let osmode = self.osmode;
        // OSNAPHATCH = 0: hatches are left out.
        if osmode & mode::HATCH == 0 && matches!(kind, EntityKind::Hatch(_)) {
            return;
        }
        let at = |p: Vec2| xf.map_or(p, |m| m.apply(p));
        if osmode & mode::END != 0
            && let EntityKind::Solid(s) | EntityKind::Trace(s) = kind
        {
            self.cands.extend(s.corners.iter().map(|c| (mode::END, at(c.xy()))));
        }
        if osmode & mode::NOD != 0
            && let EntityKind::Dimension(dm) = kind
        {
            self.cands.extend(dim_def_points(dm).into_iter().map(|p| (mode::NOD, at(p))));
        }
        for p in kind.prims() {
            let p = match xf {
                Some(m) => {
                    let p = xform_prim(&p, m);
                    if !prim_near(&p, &self.probe, self.aperture) {
                        continue;
                    }
                    p
                }
                None => p,
            };
            self.primitive(kind, p);
        }
        if osmode & mode::GCEN != 0 {
            self.closed_centroid(kind, &at);
        }
    }

    fn primitive(&mut self, kind: &EntityKind, p: Prim) {
        let osmode = self.osmode;
        let cands = &mut *self.cands;
        match &p {
            Prim::Seg(s) => {
                if osmode & mode::END != 0 {
                    cands.push((mode::END, s.start()));
                    cands.push((mode::END, s.end()));
                }
                if osmode & mode::MID != 0 {
                    cands.push((mode::MID, s.mid()));
                }
                if let Segment::Arc { arc, .. } = s {
                    if osmode & mode::CEN != 0 {
                        cands.push((mode::CEN, arc.center));
                    }
                    if osmode & mode::QUA != 0 {
                        for k in 0..4 {
                            let a = k as f64 * PI / 2.0;
                            if arc.contains_angle(a) {
                                cands.push((mode::QUA, Vec2::polar(arc.center, arc.radius, a)));
                            }
                        }
                    }
                }
            }
            Prim::Circle(c) => {
                if osmode & mode::CEN != 0 {
                    cands.push((mode::CEN, c.center));
                }
                if osmode & mode::QUA != 0 {
                    for k in 0..4 {
                        cands.push((mode::QUA, Vec2::polar(c.center, c.radius, k as f64 * PI / 2.0)));
                    }
                }
            }
            Prim::Ellipse(el) => {
                if osmode & mode::CEN != 0 {
                    cands.push((mode::CEN, el.center));
                }
                if osmode & mode::QUA != 0 {
                    // Only the quadrant points the arc passes through.
                    for k in 0..4 {
                        let t = k as f64 * PI / 2.0;
                        if cadcraft_geom::angle_in_sweep(t, el.start, el.end) {
                            cands.push((mode::QUA, el.at_param(t)));
                        }
                    }
                }
                if osmode & mode::END != 0 && !el.is_full() {
                    cands.push((mode::END, el.at_param(el.start)));
                    cands.push((mode::END, el.at_param(el.end)));
                }
                if osmode & mode::MID != 0
                    && let Some(m) = curves::ellipse_mid(el)
                {
                    cands.push((mode::MID, m));
                }
            }
            Prim::Spline(s) => {
                if osmode & mode::END != 0 && !s.closed {
                    let (lo, hi) = s.domain();
                    cands.push((mode::END, s.eval(lo)));
                    cands.push((mode::END, s.eval(hi)));
                }
                if osmode & mode::MID != 0
                    && let Some(m) = curves::spline_mid(s)
                {
                    cands.push((mode::MID, m));
                }
            }
            Prim::Point(pt) => {
                if osmode & mode::NOD != 0 && matches!(kind, EntityKind::Point(_)) {
                    cands.push((mode::NOD, *pt));
                }
            }
            Prim::Infinite { base, .. } => {
                if osmode & mode::END != 0 && matches!(kind, EntityKind::Ray(_)) {
                    cands.push((mode::END, *base));
                }
            }
            Prim::Fill(_) => {}
        }
        self.near.push(p);
    }

    fn closed_centroid(&mut self, kind: &EntityKind, at: &impl Fn(Vec2) -> Vec2) {
        // The centroid of the area a closed polyline or spline encloses.
        let pts = match kind {
            EntityKind::LwPolyline(pl) if pl.closed => {
                cadcraft_geom::Polyline { vertices: pl.vertices.clone(), closed: true }.tessellate(self.aperture / 10.0)
            }
            EntityKind::Spline(s) if s.closed => s.tessellate(1e-3),
            _ => Vec::new(),
        };
        if let Some(c) = centroid(&pts) {
            self.cands.push((mode::GCEN, at(c)));
        }
    }
}

impl Sink<'_> {
    /// A dimension snaps to what it draws, as in AutoCAD (into its block): the objects of its
    /// block when the drawing has one (read from a file), else the lines generated from it
    /// (Endpoint on their ends); Node on its definition points.
    fn dimension(&mut self, d: &Drawing, layer: &str, dm: &cadcraft_doc::Dimension, budget: &mut Budget, frozen: &[String]) {
        match dm.block.as_ref().and_then(|n| d.block(n)) {
            Some(blk) => {
                let reference = dimension_reference(blk, dm);
                block_leaves(d, &reference, layer, &Mat3::IDENTITY, None, 0, budget, Inside::snapped(frozen), &mut |be, m, _, _| {
                    self.object(&be.kind, Some(m))
                });
            }
            None => {
                let g = cadcraft_render::dimension_in(d, dm);
                for line in &g.lines {
                    let (Some(a), Some(b)) = (line.first(), line.last()) else { continue };
                    if self.osmode & mode::END != 0 {
                        self.cands.extend([(mode::END, *a), (mode::END, *b)]);
                    }
                    if self.osmode & mode::MID != 0 && line.len() == 2 {
                        self.cands.push((mode::MID, (*a + *b) * 0.5));
                    }
                    for w in line.windows(2) {
                        if let [p, q] = w {
                            let s = Prim::Seg(Segment::Line(cadcraft_geom::Line::new(*p, *q)));
                            if prim_near(&s, &self.probe, self.aperture) {
                                self.near.push(s);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The definition points of a dimension that its kind uses.
fn dim_def_points(dm: &cadcraft_doc::Dimension) -> Vec<Vec2> {
    use cadcraft_doc::DimKind;
    let pts = match dm.kind {
        DimKind::Linear { .. } | DimKind::Aligned | DimKind::ArcLength => vec![dm.defpt, dm.p13, dm.p14],
        DimKind::Radius | DimKind::Diameter => vec![dm.defpt, dm.p15],
        DimKind::Angular3P => vec![dm.defpt, dm.p13, dm.p14, dm.p15],
        DimKind::Angular => vec![dm.defpt, dm.p13, dm.p14, dm.p15, dm.p16],
        DimKind::Ordinate { .. } => vec![dm.p13, dm.p14],
    };
    pts.into_iter().map(|p| p.xy()).filter(|p| p.is_finite()).collect()
}

/// XCLIP regions in drawing coordinates, from the innermost reference out. Only a walk
/// that needs the drawn outlines pays to build them, once per copy.
#[derive(Clone, Copy)]
pub(crate) enum Clips<'a> {
    Ignore,
    Unclipped,
    Cut(&'a (cadcraft_render::clip::PolyClip, bool), &'a Clips<'a>),
}

/// The layer and reference clips in effect where the object is drawn.
pub(crate) struct LeafView<'a> {
    pub layer: &'a str,
    pub clips: Clips<'a>,
}

type VisitLeaf<'a> = dyn FnMut(&Entity, &Mat3, Option<(f64, f64)>, LeafView<'_>) + 'a;

/// Which of the objects inside a block reference [`block_leaves`] visits.
#[derive(Clone, Copy)]
pub(crate) struct Inside<'a> {
    /// Layers frozen in the viewport, whose objects are left out like those of a layer the
    /// drawing has off or frozen.
    frozen: &'a [String],
    /// Whether a dimension and a record kept as read give the objects they draw (a snap finds
    /// those) or come as they are, like the same object outside a block.
    expand: bool,
    /// Whether an expanded dimension is also visited itself (so snaps can pick up its definition
    /// points even when its cached block holds only drawn geometry).
    visit_expanded_dim: bool,
    clips: Clips<'a>,
}

impl<'a> Inside<'a> {
    /// Everything the reference draws, down to the objects a dimension or a kept record draws.
    pub(crate) fn drawn(frozen: &'a [String]) -> Self {
        Inside { frozen, expand: true, visit_expanded_dim: false, clips: Clips::Ignore }
    }

    /// As [`Inside::drawn`], carrying the clips on the way to each object.
    pub(crate) fn clipped(frozen: &'a [String]) -> Self {
        Inside { clips: Clips::Unclipped, ..Self::drawn(frozen) }
    }

    /// Everything [`Inside::drawn`] visits, plus expanded dimensions themselves so their
    /// definition points are available to Node snaps.
    fn snapped(frozen: &'a [String]) -> Self {
        Inside { frozen, expand: true, visit_expanded_dim: true, clips: Clips::Ignore }
    }
}

/// Calls `f` with each object inside the block reference `ins` that is drawn and the transform
/// placing it in the reference's space, nested references expanded ([`block_leaves`]). `budget`
/// is how many objects the caller's whole walk may still visit and goes down by those visited
/// here: one [`Budget`], started at [`MAX_BLOCK_LEAVES`], bounds a walk over every reference of a
/// drawing as it bounds a snap query. A dimension and a record kept as read come as they are, so
/// what an object gives inside a reference is what the same object gives outside one. `layer` is
/// the layer the reference is on. TRIM and EXTEND take their edges inside a reference from here.
/// `frozen` are the layers frozen in the viewport, whose objects do not come.
pub(crate) fn reference_leaves(
    d: &Drawing,
    ins: &Insert,
    layer: &str,
    frozen: &[String],
    budget: &mut Budget,
    f: &mut dyn FnMut(&EntityKind, &Mat3),
) {
    let inside = Inside { expand: false, ..Inside::drawn(frozen) };
    block_leaves(d, ins, layer, &Mat3::IDENTITY, None, 0, budget, inside, &mut |be, m, _, _| f(&be.kind, m));
}

/// Calls `f` with each object drawn by a block reference and the transform placing it, nested
/// references expanded (within [`MAX_BLOCK_DEPTH`] levels and `budget` objects); objects that
/// aren't drawn (hidden, on a layer that is off or frozen, attribute definitions) are left out.
/// The objects inside a block reference, each with its transform and, when every reference on
/// the way is in plan (`z`, from [`plan_z`]), how its Z maps to the drawing's. `inside` says
/// which of them come ([`Inside`]). `layer` is the layer the reference is drawn on, which the
/// objects on layer 0 of its block take. When it is off, the other objects are still drawn.
#[allow(clippy::too_many_arguments)]
pub(crate) fn block_leaves(
    d: &Drawing,
    ins: &Insert,
    layer: &str,
    m: &Mat3,
    z: Option<(f64, f64)>,
    depth: usize,
    budget: &mut Budget,
    inside: Inside<'_>,
    f: &mut VisitLeaf<'_>,
) {
    if depth >= MAX_BLOCK_DEPTH {
        return;
    }
    let Some(blk) = d.block(&ins.block) else { return };
    if blk.entities.is_empty() {
        return;
    }
    if !budget.off && !layer_drawn(d, layer, inside.frozen) {
        return budget.inside_off(|budget| block_leaves(d, ins, layer, m, z, depth, budget, inside, f));
    }
    let z = z.map(|(z0, zs)| (z0 - zs * blk.base.z, zs));
    for copy in ins.copy_transforms(blk.base.xy()) {
        // Each array cell spends budget too, so a huge array of tiny blocks stays bounded.
        if !budget.take(1) {
            return;
        }
        let mm = m.then_before(copy);
        let region = match inside.clips {
            Clips::Ignore => None,
            _ => cadcraft_render::xclip_region(ins, &mm),
        };
        let inside = match &region {
            Some(r) => Inside { clips: Clips::Cut(r, &inside.clips), ..inside },
            None => inside,
        };
        for be in blk.entities.iter() {
            if !budget.take(1) {
                return;
            }
            if !drawn_inside(d, be, layer, inside.frozen) {
                continue;
            }
            let layer = layer_inside(be, layer);
            match &be.kind {
                EntityKind::AttDef(_) => {}
                EntityKind::Insert(inner) => {
                    let zz = z.and_then(|z| plan_z(&be.common, inner, z));
                    block_leaves(d, inner, layer, &mm, zz, depth + 1, budget, inside, f);
                }
                // A dimension draws its block, as at the top level.
                EntityKind::Dimension(dm) if let Some(blk) = dm.block.as_ref().filter(|_| inside.expand).and_then(|n| d.block(n)) => {
                    if inside.visit_expanded_dim {
                        f(be, &mm, z, LeafView { layer, clips: inside.clips });
                    }
                    let r = dimension_reference(blk, dm);
                    let zz = z.and_then(|z| plan_z(&be.common, &r, z));
                    block_leaves(d, &r, layer, &mm, zz, depth + 1, budget, inside, f);
                }
                EntityKind::Unknown(u) if inside.expand => graphics_leaves(d, u, layer, &mm, z, depth + 1, budget, inside, f),
                // A record kept as read that comes as it is spends one count for each graphic
                // it holds as well, drawn or not: whoever takes it goes through them all to
                // find the drawn ones, in every reference.
                EntityKind::Unknown(u) => {
                    if !budget.take(u.graphics.len()) {
                        return;
                    }
                    f(be, &mm, z, LeafView { layer, clips: inside.clips });
                }
                _ => f(be, &mm, z, LeafView { layer, clips: inside.clips }),
            }
        }
    }
}

/// How a block reference in plan maps its block's Z to the drawing's, given `outer`, the map of
/// the coordinates it is placed in (`(z0, zs)`: drawing Z = `z0 + zs * z`); `None` for a
/// reference in a tilted or mirrored plane, whose contents keep the reference's own Z.
pub(crate) fn plan_z(common: &cadcraft_doc::Common, ins: &Insert, outer: (f64, f64)) -> Option<(f64, f64)> {
    let n = common.extrusion;
    if n.x.abs() > 1e-9 || n.y.abs() > 1e-9 || n.z <= 0.0 {
        return None;
    }
    // The block's base point is taken off where the block is looked up, in `block_leaves`.
    let (z0, zs) = outer;
    let z = (z0 + zs * ins.insert.z, zs * ins.scale.z);
    (z.0.is_finite() && z.1.is_finite()).then_some(z)
}

/// The layer `e`, inside something drawn on `layer`, is drawn on: layer 0 takes that layer.
fn layer_inside<'a>(e: &'a Entity, layer: &'a str) -> &'a str {
    if e.common.layer == "0" { layer } else { &e.common.layer }
}

/// Whether what is on `layer` is drawn: the layer is on, and not frozen in the drawing or among
/// `frozen`, those frozen in the viewport.
pub(crate) fn layer_drawn(d: &Drawing, layer: &str, frozen: &[String]) -> bool {
    d.layer(layer).is_none_or(cadcraft_doc::Layer::visible) && !frozen.iter().any(|l| l.eq_ignore_ascii_case(layer))
}

/// Whether `e`, inside a block reference or a record's graphics on `layer`, is drawn: not hidden,
/// and on a layer that is on and not frozen. A block reference on a layer that is off is gone
/// through too: what its block has on other layers is drawn.
pub(crate) fn drawn_inside(d: &Drawing, e: &Entity, layer: &str, frozen: &[String]) -> bool {
    let layer = layer_inside(e, layer);
    let outlives = || {
        matches!(e.kind, EntityKind::Insert(_)) && d.layer(layer).is_some_and(|l| !l.frozen) && !frozen.iter().any(|l| l.eq_ignore_ascii_case(layer))
    };
    e.common.visible && !d.is_hidden_object(e.handle) && (layer_drawn(d, layer, frozen) || outlives())
}

/// Whether the block reference `ins`, on `layer`, draws one of its attributes, its block's
/// definitions being `definitions`. `outer` is what layer 0 means where it is.
pub(crate) fn attributes_draw(
    d: &Drawing,
    ins: &Insert,
    definitions: &crate::select::AttributeDefinitions<'_>,
    layers: (&str, &str),
    frozen: &[String],
) -> bool {
    let attmode = d.header.i64("ATTMODE", 1);
    ins.attribs.iter().any(|a| crate::select::attribute_drawn(d, a, definitions, layers, attmode, frozen))
}

/// Whether the block reference `ins`, `depth` blocks down, draws anything: an attribute, or an
/// object of its block ([`block_draws`]).
fn contents_drawn(d: &Drawing, ins: &Insert, layers: (&str, &str), frozen: &[String], depth: usize, budget: &mut usize) -> bool {
    (!ins.attribs.is_empty() && attributes_draw(d, ins, &crate::select::attribute_definitions(d.block(&ins.block)), layers, frozen))
        || block_draws(d, ins, layers.0, frozen, depth, budget)
}

/// Whether the block reference `ins`, `depth` blocks down on `layer`, draws an object of its block
/// or of one nested in it. Stops at the first one found, or after `budget` objects, which goes
/// down by those gone through.
pub(crate) fn block_draws(d: &Drawing, ins: &Insert, layer: &str, frozen: &[String], depth: usize, budget: &mut usize) -> bool {
    let attmode = d.header.i64("ATTMODE", 1);
    for be in d.block(&ins.block).into_iter().flat_map(|b| b.entities.iter()) {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        let drawn = drawn_inside(d, be, layer, frozen)
            && match &be.kind {
                EntityKind::Insert(inner) => {
                    depth + 1 < MAX_BLOCK_DEPTH && contents_drawn(d, inner, (layer_inside(be, layer), layer), frozen, depth + 1, budget)
                }
                // A constant one draws its value, unless the reference carries that attribute.
                EntityKind::AttDef(a) => {
                    let tag = cadcraft_doc::TagKey(&a.tag);
                    a.constant
                        && cadcraft_render::attribute_shown(a.invisible, attmode)
                        && !ins.attribs.iter().any(|c| cadcraft_doc::TagKey(&c.tag) == tag)
                }
                // By its graphics, as the renderer draws them, or by its picture.
                EntityKind::Unknown(u) => {
                    u.is_ole_frame()
                        || u.graphics.iter().any(|g| {
                            if *budget == 0 {
                                return false;
                            }
                            *budget -= 1;
                            drawn_inside(d, g, layer_inside(be, layer), frozen)
                                && match &g.kind {
                                    EntityKind::Insert(inner) => {
                                        let held = layer_inside(be, layer);
                                        depth + 1 < MAX_BLOCK_DEPTH
                                            && contents_drawn(d, inner, (layer_inside(g, held), held), frozen, depth + 1, budget)
                                    }
                                    _ => true,
                                }
                        })
                }
                _ => true,
            };
        if drawn {
            return true;
        }
    }
    false
}

/// Calls `f` with each object the graphics of a record kept as read draw (a proxy's, #2697, or a
/// kept dimension's reference to its block, #3438) and the transform `m` placing it, as the
/// renderer draws them: like a block's contents, so graphics on a layer that is off or frozen
/// are left out. The fill hatches are too: each filled shape's outline is drawn as well, and the
/// hatch's sides would offer snaps inside it. `z` is as in [`block_leaves`]; it is passed on only to
/// the contents of block references, as the graphics themselves carry the record's handle and
/// can't be looked up by it. Inside a block (`depth` above 0) each graphic gone through, drawn or
/// not, spends one of `budget`, as the block's own objects do.
#[allow(clippy::too_many_arguments)]
fn graphics_leaves(
    d: &Drawing,
    u: &cadcraft_doc::Unknown,
    layer: &str,
    m: &Mat3,
    z: Option<(f64, f64)>,
    depth: usize,
    budget: &mut Budget,
    inside: Inside<'_>,
    f: &mut VisitLeaf<'_>,
) {
    let drawn = graphic_drawn(d, u, inside.frozen);
    for g in &u.graphics {
        if depth > 0 && !budget.take(1) {
            return;
        }
        if !drawn(g) {
            continue;
        }
        match &g.kind {
            EntityKind::Insert(inner) => {
                let zz = z.and_then(|z| plan_z(&g.common, inner, z));
                block_leaves(d, inner, layer_inside(g, layer), m, zz, depth, budget, inside, f);
            }
            _ => f(g, m, None, LeafView { layer: layer_inside(g, layer), clips: inside.clips }),
        }
    }
}

/// The graphics of the record kept as read `u` that are drawn, as the renderer draws them: like
/// a block's contents, so not the hidden ones nor those on a layer that is off, frozen or among
/// `frozen` (the layers frozen in the viewport); those on layer 0 take the layer of the record,
/// which is drawn.
/// The fill hatches are left out too, each filled shape's outline being drawn as well. A snap
/// and a TRIM or EXTEND edge both take a proxy's geometry from here.
pub(crate) fn drawn_graphics<'a>(
    d: &'a Drawing,
    u: &'a cadcraft_doc::Unknown,
    frozen: &'a [String],
) -> impl Iterator<Item = &'a cadcraft_doc::Entity> {
    let drawn = graphic_drawn(d, u, frozen);
    u.graphics.iter().filter(move |g| drawn(g))
}

/// Whether a graphic of `u` is among the [`drawn_graphics`].
fn graphic_drawn<'a>(d: &'a Drawing, u: &cadcraft_doc::Unknown, frozen: &'a [String]) -> impl Fn(&Entity) -> bool + use<'a> {
    // An OLE frame whose picture is loaded is drawn as the picture, not as its proxy graphics (render, extents).
    let pictured = u.is_ole_frame() && cadcraft_doc::ole_frame(&u.tags).is_some() && cadcraft_doc::has_ole_picture(d, u);
    let on_record = |g: &Entity| g.common.visible && g.common.layer == "0";
    move |g| !pictured && !matches!(g.kind, EntityKind::Hatch(_)) && (on_record(g) || drawn_inside(d, g, "0", frozen))
}

/// The reference that places a dimension's block as the renderer draws it: the block holds world
/// geometry, moved by the insertion point (DXF group 12, which an older AutoCAD sets for a moved
/// dimension; #2634).
fn dimension_reference(blk: &cadcraft_doc::Block, dm: &cadcraft_doc::Dimension) -> Insert {
    Insert {
        block: blk.name.clone(),
        insert: blk.base + dm.insertion_point,
        scale: cadcraft_geom::Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    }
}

/// Whether `p` comes within `aperture` of the box `probe`.
fn prim_near(p: &Prim, probe: &Bounds2, aperture: f64) -> bool {
    let b = match p {
        Prim::Seg(s) => s.bounds(),
        Prim::Circle(c) => c.bounds(),
        Prim::Ellipse(e) => e.bounds(),
        Prim::Spline(s) => Bounds2::from_points(s.control.iter().copied()),
        Prim::Point(q) => Bounds2::new(*q, *q),
        Prim::Infinite { .. } => return true,
        Prim::Fill(f) => Bounds2::from_points(f.iter().copied()),
    };
    b.expand(aperture).intersects(probe)
}

/// The unit direction `v` has once `m` places it: zero only when the placed vector has no length
/// or is not finite. Its length is compared with zero, not with the drawing tolerance, so a
/// direction keeps pointing the same way however small or large the scale of `m` is.
pub(crate) fn placed_dir(v: Vec2, m: &Mat3) -> Vec2 {
    let v = m.apply_vec(v);
    let len = v.len();
    if len > 0.0 && len.is_finite() { v / len } else { Vec2::ZERO }
}

/// `p` placed by the affine transform `m`, exactly: circles and arcs under a non-uniform scale
/// become ellipses and elliptical arcs. An xline or a ray keeps its direction at any scale
/// ([`placed_dir`]).
pub(crate) fn xform_prim(p: &Prim, m: &Mat3) -> Prim {
    let mirror = m.is_mirroring();
    match p {
        Prim::Seg(Segment::Line(l)) => Prim::Seg(Segment::Line(cadcraft_geom::Line::new(m.apply(l.a), m.apply(l.b)))),
        Prim::Seg(Segment::Arc { arc, ccw }) => match m.similarity_scale() {
            Some(s) => {
                let c = m.apply(arc.center);
                let (a0, a1) = (c.angle_to(m.apply(arc.start_point())), c.angle_to(m.apply(arc.end_point())));
                let (start, end) = if mirror { (a1, a0) } else { (a0, a1) };
                Prim::Seg(Segment::Arc { arc: cadcraft_geom::Arc::new(c, arc.radius * s, start, end), ccw: *ccw != mirror })
            }
            None => {
                let e = Ellipse { center: arc.center, major: Vec2::X * arc.radius, ratio: 1.0, start: arc.start, end: arc.end };
                Prim::Ellipse(e.transformed(m))
            }
        },
        Prim::Circle(c) => match m.similarity_scale() {
            Some(s) => Prim::Circle(Circle::new(m.apply(c.center), c.radius * s)),
            None => Prim::Ellipse(Ellipse::full(c.center, Vec2::X * c.radius, 1.0).transformed(m)),
        },
        Prim::Ellipse(e) => Prim::Ellipse(e.transformed(m)),
        Prim::Spline(s) => {
            let mut s = s.clone();
            s.control.iter_mut().chain(s.fit.iter_mut()).for_each(|q| *q = m.apply(*q));
            Prim::Spline(s)
        }
        Prim::Point(q) => Prim::Point(m.apply(*q)),
        Prim::Infinite { base, dir, ray } => Prim::Infinite { base: m.apply(*base), dir: placed_dir(*dir, m), ray: *ray },
        Prim::Fill(f) => Prim::Fill(f.iter().map(|q| m.apply(*q)).collect()),
    }
}

/// Every deferred tangent and perpendicular within `aperture` of `cursor`, for Tab: one per curve
/// and mode, in drawing order (the caller ranks them), so Tab can go from the tangent to the
/// perpendicular on the same circle, and to the deferred snap of each curve nearby. A click takes
/// the nearest one ([`deferred_hit`]).
fn deferred_hits(prims: &[Prim], sources: &[Option<SnapSource>], cursor: Vec2, aperture: f64, osmode: u32, clip: Option<Bounds2>) -> Vec<SnapHit> {
    let mut hits = Vec::new();
    if osmode & (mode::TAN | mode::PER) == 0 {
        return hits;
    }
    for (i, p) in prims.iter().enumerate() {
        let curve = match p {
            Prim::Circle(c) => SnapCurve::Circle { center: c.center, radius: c.radius },
            Prim::Seg(Segment::Arc { arc, .. }) => SnapCurve::Arc { center: arc.center, radius: arc.radius, start: arc.start, end: arc.end },
            Prim::Seg(Segment::Line(l)) => SnapCurve::Line { a: l.a, b: l.b },
            Prim::Infinite { base, dir, .. } => SnapCurve::Line { a: *base, b: *base + *dir },
            _ => continue,
        };
        // Where the curve was picked: a circle's, an arc's or a segment's own span, an xline/ray
        // anywhere.
        let at = match curve {
            SnapCurve::Circle { center, radius } => Circle::new(center, radius).closest(cursor),
            SnapCurve::Arc { center, radius, start, end } => cadcraft_geom::Arc::new(center, radius, start, end).closest(cursor),
            SnapCurve::Line { a, b } => {
                let l = cadcraft_geom::Line::new(a, b);
                if matches!(p, Prim::Seg(_)) { l.closest(cursor) } else { l.project(cursor) }
            }
        };
        if !(at.is_finite() && clip.is_none_or(|c| c.contains(at)) && at.dist(cursor) <= aperture) {
            continue;
        }
        let source = sources.get(i).copied().flatten();
        let modes: &[(u32, &'static str)] = match curve {
            SnapCurve::Circle { .. } | SnapCurve::Arc { .. } => &[(mode::TAN, "Deferred Tangent"), (mode::PER, "Deferred Perpendicular")],
            SnapCurve::Line { .. } => &[(mode::PER, "Deferred Perpendicular")],
        };
        for &(m, name) in modes.iter().filter(|(m, _)| osmode & m != 0) {
            hits.push(SnapHit { point: at, mode: m, name, viewport: None, deferred: Some(Deferred { mode: m, curve, at }), source });
        }
    }
    hits
}

/// The nearest deferred tangent/perpendicular within `aperture` of `cursor`.
fn deferred_hit(prims: &[Prim], sources: &[Option<SnapSource>], cursor: Vec2, aperture: f64, osmode: u32, clip: Option<Bounds2>) -> Option<SnapHit> {
    let mut best: Option<(f64, SnapHit)> = None;
    for (i, p) in prims.iter().enumerate() {
        let curve = match p {
            Prim::Circle(c) => SnapCurve::Circle { center: c.center, radius: c.radius },
            Prim::Seg(Segment::Arc { arc, .. }) => SnapCurve::Arc { center: arc.center, radius: arc.radius, start: arc.start, end: arc.end },
            Prim::Seg(Segment::Line(l)) => SnapCurve::Line { a: l.a, b: l.b },
            Prim::Infinite { base, dir, .. } => SnapCurve::Line { a: *base, b: *base + *dir },
            _ => continue,
        };
        let (m, name, at) = match curve {
            SnapCurve::Circle { center, radius } if osmode & mode::TAN != 0 => {
                (mode::TAN, "Deferred Tangent", Circle::new(center, radius).closest(cursor))
            }
            SnapCurve::Circle { center, radius } if osmode & mode::PER != 0 => {
                (mode::PER, "Deferred Perpendicular", Circle::new(center, radius).closest(cursor))
            }
            SnapCurve::Arc { center, radius, start, end } if osmode & mode::TAN != 0 => {
                (mode::TAN, "Deferred Tangent", cadcraft_geom::Arc::new(center, radius, start, end).closest(cursor))
            }
            SnapCurve::Arc { center, radius, start, end } if osmode & mode::PER != 0 => {
                (mode::PER, "Deferred Perpendicular", cadcraft_geom::Arc::new(center, radius, start, end).closest(cursor))
            }
            SnapCurve::Line { a, b } if osmode & mode::PER != 0 => {
                // Pick on the drawn extent: a segment's own span, an xline/ray anywhere.
                let l = cadcraft_geom::Line::new(a, b);
                (mode::PER, "Deferred Perpendicular", if matches!(p, Prim::Seg(_)) { l.closest(cursor) } else { l.project(cursor) })
            }
            _ => continue,
        };
        let dd = at.dist(cursor);
        if at.is_finite() && clip.is_none_or(|c| c.contains(at)) && dd <= aperture && best.is_none_or(|(bd, _)| dd < bd) {
            let source = sources.get(i).copied().flatten();
            best = Some((dd, SnapHit { point: at, mode: m, name, viewport: None, deferred: Some(Deferred { mode: m, curve, at }), source }));
        }
    }
    best.map(|(_, h)| h)
}

/// Solve a line whose ends may be deferred tangent/perpendicular snaps: returns its two
/// endpoints (in the order given), or `None` when there is no such line (a point inside the
/// circle it should be tangent to, concentric circles, non-parallel lines both perpendicular to
/// it, degenerate or non-finite geometry). Among several solutions, the one whose deferred
/// points lie closest to where the curves were picked wins (as AutoCAD does).
pub fn resolve_deferred(a: LineEnd, b: LineEnd) -> Option<(Vec2, Vec2)> {
    match (a, b) {
        (LineEnd::Point(p), LineEnd::Point(q)) => (p.is_finite() && q.is_finite()).then_some((p, q)),
        (LineEnd::Point(_), LineEnd::Deferred(_)) => resolve_deferred(b, a).map(|(q, p)| (p, q)),
        (LineEnd::Deferred(d), LineEnd::Point(p)) => {
            if !p.is_finite() {
                return None;
            }
            let cands: Vec<Vec2> = match d.mode {
                mode::TAN => d.curve.tangents(p),
                mode::PER => d.curve.perpendiculars(p, d.at),
                _ => Vec::new(),
            };
            pick_best(cands.into_iter().map(|t| (t, p)), d.at, None)
        }
        (LineEnd::Deferred(d1), LineEnd::Deferred(d2)) => {
            let pairs = deferred_pairs(&d1, &d2).or_else(|| deferred_pairs(&d2, &d1).map(|v| v.into_iter().map(|(q, p)| (p, q)).collect()))?;
            pick_best(pairs.into_iter(), d1.at, Some(d2.at))
        }
    }
}

/// Candidate lines between two deferred snaps (`None` when this order isn't handled; the
/// caller retries swapped).
fn deferred_pairs(d1: &Deferred, d2: &Deferred) -> Option<Vec<(Vec2, Vec2)>> {
    use SnapCurve::{Circle as C, Line as L};
    // The math below is on the circle an arc lies on; the sweep is checked afterwards.
    let circle_of = |c: SnapCurve| match c {
        SnapCurve::Circle { center, radius } | SnapCurve::Arc { center, radius, .. } => C { center, radius },
        other => other,
    };
    let pairs = match ((d1.mode, circle_of(d1.curve)), (d2.mode, circle_of(d2.curve))) {
        ((mode::TAN, C { center: c1, radius: r1 }), (mode::TAN, C { center: c2, radius: r2 })) => {
            Circle::new(c1, r1).common_tangents(&Circle::new(c2, r2))
        }
        // Perpendicular to a circle = through its center.
        ((mode::TAN, C { center, radius }), (mode::PER, C { center: k, radius: rk })) => Circle::new(center, radius)
            .tangent_points(k)
            .into_iter()
            .flat_map(|t| {
                let u = (t - k).normalized();
                [(t, k + u * rk), (t, k - u * rk)]
            })
            .collect(),
        // Perpendicular to a line: the tangent runs along the line's normal.
        ((mode::TAN, C { center, radius }), (mode::PER, L { a, b })) => {
            let Some(v) = line_dir(a, b) else { return Some(Vec::new()) };
            let l = cadcraft_geom::Line::new(a, b);
            [center + v * radius, center - v * radius].into_iter().map(|t| (t, l.project(t))).collect()
        }
        ((mode::PER, C { center: k1, radius: r1 }), (mode::PER, C { center: k2, radius: r2 })) => {
            let u = (k2 - k1).normalized();
            if u == Vec2::ZERO {
                return Some(Vec::new());
            }
            let mut v = Vec::new();
            for s1 in [1.0, -1.0] {
                for s2 in [1.0, -1.0] {
                    v.push((k1 + u * (r1 * s1), k2 + u * (r2 * s2)));
                }
            }
            v
        }
        ((mode::PER, C { center: k, radius: rk }), (mode::PER, L { a, b })) => {
            let Some(v) = line_dir(a, b) else { return Some(Vec::new()) };
            let f = cadcraft_geom::Line::new(a, b).project(k);
            let u = if f.dist(k) > cadcraft_geom::EPS { (f - k).normalized() } else { v.perp() };
            vec![(k + u * rk, f), (k - u * rk, f)]
        }
        ((mode::PER, L { a: a1, b: b1 }), (mode::PER, L { a: a2, b: b2 })) => {
            // Only parallel lines share a perpendicular; it passes through the first pick.
            let (Some(v1), Some(v2)) = (line_dir(a1, b1), line_dir(a2, b2)) else { return Some(Vec::new()) };
            if v1.cross(v2).abs() > 1e-9 {
                return Some(Vec::new());
            }
            let p = cadcraft_geom::Line::new(a1, b1).project(d1.at);
            vec![(p, cadcraft_geom::Line::new(a2, b2).project(p))]
        }
        _ => return None,
    };
    // A solution on an arc's circle that falls off the arc is no solution: the line would touch
    // the circle, not the arc that was picked.
    Some(pairs.into_iter().filter(|(p, q)| d1.curve.contains(*p) && d2.curve.contains(*q)).collect())
}

/// Unit direction of the line through `a` and `b`, if it has one.
fn line_dir(a: Vec2, b: Vec2) -> Option<Vec2> {
    let v = (b - a).normalized();
    (v != Vec2::ZERO && v.is_finite()).then_some(v)
}

/// The finite, non-degenerate candidate closest to the picks.
fn pick_best(cands: impl Iterator<Item = (Vec2, Vec2)>, at1: Vec2, at2: Option<Vec2>) -> Option<(Vec2, Vec2)> {
    cands
        .filter(|(p, q)| p.is_finite() && q.is_finite() && p.dist(*q) > cadcraft_geom::EPS)
        .map(|(p, q)| (p.dist(at1) + at2.map_or(0.0, |a| q.dist(a)), (p, q)))
        .filter(|(cost, _)| cost.is_finite())
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, l)| l)
}

/// Full circles are stored as zero-sweep arcs in `prim_segments`; give them a full sweep.
fn fix_circle(s: &Segment) -> Segment {
    match *s {
        Segment::Arc { arc, ccw } if (arc.start - arc.end).abs() < 1e-15 => {
            Segment::Arc { arc: cadcraft_geom::Arc { start: 0.0, end: cadcraft_geom::TAU - 1e-12, ..arc }, ccw }
        }
        other => other,
    }
}

fn centroid(pts: &[Vec2]) -> Option<Vec2> {
    let n = pts.len();
    if n < 3 {
        return None;
    }
    let mut a = 0.0;
    let mut c = Vec2::ZERO;
    for i in 0..n {
        let (p, q) = (pts.get(i)?, pts.get((i + 1) % n)?);
        let cr = p.cross(*q);
        a += cr;
        c += (*p + *q) * cr;
    }
    if a.abs() < 1e-12 { None } else { Some(c / (3.0 * a)) }
}

/// Constrain `p` relative to `base` to the nearest multiple of 90° (ortho).
pub fn ortho(base: Vec2, p: Vec2) -> Vec2 {
    let d = p - base;
    if d.x.abs() >= d.y.abs() { Vec2::new(p.x, base.y) } else { Vec2::new(base.x, p.y) }
}

/// [`ortho`] along axes turned by `angle` radians (the current UCS's).
pub fn ortho_at(base: Vec2, p: Vec2, angle: f64) -> Vec2 {
    if !angle.is_finite() || angle == 0.0 {
        return ortho(base, p);
    }
    let d = (p - base).rotate(-angle);
    let along = if d.x.abs() >= d.y.abs() { Vec2::new(d.x, 0.0) } else { Vec2::new(0.0, d.y) };
    let r = base + along.rotate(angle);
    if r.is_finite() { r } else { p }
}

/// Polar tracking: if the direction base→p is within `tol` radians of a multiple of `inc`,
/// return the point projected onto that ray and the angle.
pub fn polar(base: Vec2, p: Vec2, inc: f64, tol: f64) -> Option<(Vec2, f64)> {
    if inc <= 1e-9 {
        return None;
    }
    let d = p - base;
    let len = d.len();
    if len < 1e-12 {
        return None;
    }
    let a = d.angle();
    let k = (a / inc).round();
    let snapped = k * inc;
    if (a - snapped).abs() <= tol {
        let dir = Vec2::from_angle(snapped);
        Some((base + dir * d.dot(dir), cadcraft_geom::norm_angle(snapped)))
    } else {
        None
    }
}

/// Grid snap: the nearest point of the grid of `unit` spacing through `origin`, turned by
/// `angle` (radians) about it.
pub fn grid_snap(p: Vec2, unit: Vec2, origin: Vec2, angle: f64) -> Vec2 {
    let angle = if angle.is_finite() { angle } else { 0.0 };
    let q = (p - origin).rotate(-angle);
    let sx = if unit.x > 1e-12 { (q.x / unit.x).round() * unit.x } else { q.x };
    let sy = if unit.y > 1e-12 { (q.y / unit.y).round() * unit.y } else { q.y };
    let s = origin + Vec2::new(sx, sy).rotate(angle);
    if s.is_finite() { s } else { p }
}

/// The snap grid's origin (SNAPBASE) and rotation in radians (SNAPANG, in degrees) of a drawing,
/// as stored: in the UCS ([`grid_frame_in`] places them in the world).
pub fn grid_frame(d: &Drawing) -> (Vec2, f64) {
    let base = d.header.point("SNAPBASE").map(|p| p.xy()).filter(|p| p.is_finite()).unwrap_or(Vec2::ZERO);
    (base, d.header.f64("SNAPANG", 0.0).to_radians())
}

/// The snap grid's origin and rotation in world coordinates, for `space`: SNAPBASE is a point of
/// the current UCS and SNAPANG is measured from its X axis, so the grid and grid snap lie in the
/// UCS (in the World UCS while it is tilted out of the XY plane).
pub fn grid_frame_in(d: &Drawing, space: &Space) -> (Vec2, f64) {
    let (base, angle) = grid_frame(d);
    let ucs = crate::ucs::current_frame(d, space);
    if !ucs.is_planar() {
        return (base, angle);
    }
    let (o, a) = (ucs.to_wcs(base), ucs.rotation() + angle);
    if o.is_finite() && a.is_finite() { (o, a) } else { (base, angle) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::{Common, Line};
    use cadcraft_geom::Vec3;

    fn drawing() -> Drawing {
        let mut d = Drawing::new_imperial();
        let l = |a: (f64, f64), b: (f64, f64)| EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) });
        d.add(&Space::Model, Common::default(), l((0.0, 0.0), (10.0, 0.0))).unwrap();
        d.add(&Space::Model, Common::default(), l((5.0, -5.0), (5.0, 5.0))).unwrap();
        d.add(&Space::Model, Common::default(), EntityKind::Circle(cadcraft_doc::Circle { center: Vec3::new(20.0, 0.0, 0.0), radius: 2.0 })).unwrap();
        d
    }

    #[test]
    fn alignment_targets_stay_on_a_ray_and_off_frozen_layers() {
        let mut d = Drawing::new_imperial();
        let ray = |base: (f64, f64)| EntityKind::Ray(cadcraft_doc::RayLine { base: Vec3::new(base.0, base.1, 0.0), dir: Vec3::new(1.0, 0.0, 0.0) });
        d.add(&Space::Model, Common::default(), ray((0.0, 0.0))).unwrap();
        // Behind the ray: its base is the nearest point, out of a small aperture.
        assert_eq!(nearest_with_direction(&d, &Space::Model, Vec2::new(-5.0, 0.0), 0.5, &[], Handle(0)), None);
        let (at, _) = nearest_with_direction(&d, &Space::Model, Vec2::new(-0.2, 0.1), 0.5, &[], Handle(0)).unwrap();
        assert!(at.dist(Vec2::ZERO) < 1e-12, "{at:?}");
        let (at, _) = nearest_with_direction(&d, &Space::Model, Vec2::new(5.0, 0.1), 0.5, &[], Handle(0)).unwrap();
        assert!(at.dist(Vec2::new(5.0, 0.0)) < 1e-12, "{at:?}");
        // A line on a layer frozen in the viewport isn't a target.
        let mut d = drawing();
        d.ensure_layer("Hidden");
        let c = Common { layer: "Hidden".into(), ..Common::default() };
        let l = EntityKind::Line(Line { a: Vec3::new(0.0, 30.0, 0.0), b: Vec3::new(10.0, 30.0, 0.0) });
        d.add(&Space::Model, c, l).unwrap();
        assert!(nearest_with_direction(&d, &Space::Model, Vec2::new(5.0, 30.1), 0.5, &[], Handle(0)).is_some());
        assert_eq!(nearest_with_direction(&d, &Space::Model, Vec2::new(5.0, 30.1), 0.5, &["HIDDEN".to_string()], Handle(0)), None);
    }

    /// A proxy snaps to its graphics as the renderer draws them: not to those on a layer that is
    /// off or frozen (in the drawing or the viewport), though the proxy's own layer is visible;
    /// those on layer 0 take the proxy's. Inside a block the same, beside a visible line that keeps
    /// the block in reach.
    #[test]
    fn proxy_graphics_on_hidden_layers_offer_no_snaps() {
        let mut d = drawing();
        for (name, on, frozen) in [("OFF", false, false), ("ICE", true, true), ("VP", true, false)] {
            d.ensure_layer(name);
            let l = d.layer_mut(name).unwrap();
            (l.on, l.frozen) = (on, frozen);
        }
        let line = |layer: &str, y: f64| cadcraft_doc::Entity {
            common: Common { layer: layer.into(), ..Common::default() },
            ..cadcraft_doc::Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(0.0, y, 0.0), b: Vec3::new(10.0, y, 0.0) }))
        };
        let graphics = vec![line("OFF", 20.0), line("0", 25.0), line("ICE", 30.0), line("VP", 35.0)];
        let proxy = EntityKind::Unknown(cadcraft_doc::Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics });
        d.add(&Space::Model, Common::default(), proxy.clone()).unwrap();
        let mut blk = cadcraft_doc::Block::new("PROXIES");
        blk.entities.push(cadcraft_doc::Entity::new(Handle(1), proxy));
        blk.entities.push(line("0", 21.0));
        d.blocks.insert("PROXIES".into(), std::sync::Arc::new(blk));
        let ins = cadcraft_doc::Insert {
            block: "PROXIES".into(),
            insert: Vec3::new(100.0, 0.0, 0.0),
            scale: Vec3::new(1.0, 1.0, 1.0),
            ..Default::default()
        };
        d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        let frozen = ["vp".to_string()];
        let end = |x: f64, y: f64| {
            let at = Vec2::new(x, y);
            osnap_all_with_frozen(&d, &Space::Model, at + Vec2::new(0.02, -0.01), 0.5, mode::END, None, false, &frozen)
                .into_iter()
                .any(|h| h.point.dist(at) < 1e-9)
        };
        for x in [10.0, 110.0] {
            assert!(end(x, 25.0), "layer 0 at {x}");
            for y in [20.0, 30.0, 35.0] {
                assert!(!end(x, y), "hidden at ({x}, {y})");
            }
        }
        assert!(end(110.0, 21.0), "the block's own line");
    }

    /// The graphics of a proxy in a block spend the walk's budget, drawn or not: an array of a
    /// proxy with many graphics stops where it runs out.
    #[test]
    fn a_proxy_in_a_block_spends_the_budget_on_its_graphics() {
        for visible in [true, false] {
            let mut d = drawing();
            let mut graphic = Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) }));
            graphic.common.visible = visible;
            let graphics = vec![graphic; 100];
            let proxy = EntityKind::Unknown(cadcraft_doc::Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics });
            let mut b = cadcraft_doc::Block::new("P");
            b.entities.push(Entity::new(Handle(0x900), proxy));
            d.blocks.insert("P".into(), std::sync::Arc::new(b));
            let ins = Insert { block: "P".into(), cols: 10, rows: 1, col_spacing: 5.0, ..Insert::default() };
            for (allowed, enough) in [(250, false), (5000, true)] {
                let (mut budget, mut seen) = (Budget::new(allowed), 0);
                block_leaves(&d, &ins, "0", &Mat3::IDENTITY, None, 0, &mut budget, Inside::drawn(&[]), &mut |_, _, _, _| seen += 1);
                assert_eq!(budget.spent(), !enough, "visible: {visible}, {allowed} allowed");
                assert!(seen <= allowed, "{seen} visited, {allowed} allowed");
                // What fits is still visited, up to where the walk stops.
                assert_eq!(seen > 100, visible, "{seen} visited, {allowed} allowed");
                assert!(!enough || !visible || seen == 1000, "{seen} visited");
            }
        }
    }

    /// An OLE frame with proxy line graphics: its picture is drawn instead of them when loaded, so snap and TRIM (which
    /// both read `drawn_graphics`) must not see the lines then, and still see them with no picture.
    #[test]
    fn a_pictured_ole_frame_has_no_snap_or_trim_geometry_from_its_proxy_graphics() {
        let tag = |code: i32, value: &str| cadcraft_doc::RawTag { code, value: value.into() };
        let line =
            cadcraft_doc::Entity::new(cadcraft_doc::Handle(0), EntityKind::Line(Line { a: Vec3::new(1.0, 1.0, 0.0), b: Vec3::new(5.0, 5.0, 0.0) }));
        let u = cadcraft_doc::Unknown {
            dxf_type: "OLE2FRAME".into(),
            tags: vec![tag(10, "0"), tag(20, "10"), tag(11, "20"), tag(21, "0"), tag(310, &"AB".repeat(8))],
            graphics: vec![line],
        };
        let mut d = Drawing::new_imperial();
        d.add(&Space::Model, Common::default(), EntityKind::Unknown(u.clone())).unwrap();
        let end = |d: &Drawing| osnap(d, &Space::Model, Vec2::new(5.0, 5.0), 0.5, mode::END, None, false);
        assert!(end(&d).is_some(), "no picture: the proxy line's end snaps");
        assert_eq!(drawn_graphics(&d, &u, &[]).count(), 1, "no picture: TRIM sees the proxy line");

        let key = cadcraft_doc::ole_key(&u.tags).unwrap();
        d.rasters.insert_ole(key, std::sync::Arc::new(cadcraft_doc::Raster::new(1, 1, vec![0; 4]).unwrap()));
        assert!(end(&d).is_none(), "a picture: the proxy line is not drawn, so it does not snap");
        assert_eq!(drawn_graphics(&d, &u, &[]).count(), 0, "a picture: TRIM does not see the proxy line");
    }
    #[test]
    fn endpoint_and_mid() {
        let d = drawing();
        let h = osnap(&d, &Space::Model, Vec2::new(9.8, 0.1), 0.5, mode::END | mode::MID, None, false).unwrap();
        assert_eq!(h.point, Vec2::new(10.0, 0.0));
        let m = osnap(&d, &Space::Model, Vec2::new(5.1, 0.1), 0.5, mode::MID, None, false).unwrap();
        assert_eq!(m.point, Vec2::new(5.0, 0.0));
    }

    /// Blank MTEXT frames over the cursor are for picking: thousands of them, with their insertion
    /// points out of reach, must not crowd a real endpoint out of the snap candidates (#2810).
    #[test]
    fn blank_mtext_frames_do_not_crowd_out_snap_candidates() {
        for line_first in [true, false] {
            let mut d = Drawing::new_metric();
            let line = EntityKind::Line(Line { a: Vec3::new(5.2, -1.0, 0.0), b: Vec3::new(30.0, -1.0, 0.0) });
            if line_first {
                d.add(&Space::Model, Common::default(), line.clone()).unwrap();
            }
            for _ in 0..2100 {
                let t = cadcraft_doc::MText {
                    insert: Vec3::new(0.0, 0.0, 0.0),
                    height: 2.5,
                    width: 10.0,
                    attach: 1,
                    rotation: 0.0,
                    style: "Standard".into(),
                    contents: "  ".into(),
                    line_spacing: 1.0,
                    line_spacing_exact: false,
                    columns: None,
                    background: None,
                };
                d.add(&Space::Model, Common::default(), EntityKind::MText(t)).unwrap();
            }
            if !line_first {
                d.add(&Space::Model, Common::default(), line).unwrap();
            }
            // The cursor is inside every box (x 0..10, y -2.5..0), 0.2 from the line's end.
            let h = osnap(&d, &Space::Model, Vec2::new(5.0, -1.0), 0.5, mode::END, None, false).unwrap();
            assert_eq!(h.point, Vec2::new(5.2, -1.0), "line first: {line_first}");
            // A blank MTEXT whose insertion point is in the aperture keeps its INS snap.
            let h = osnap(&d, &Space::Model, Vec2::new(0.1, -0.1), 0.5, mode::INS, None, false).unwrap();
            assert_eq!(h.point, Vec2::new(0.0, 0.0), "line first: {line_first}");
        }
    }

    /// 2001 blank MTEXT frames covering `cursor` (insertion points at `ins_at`), drawn before a
    /// LINE whose end is at `cursor`: the END snap found with `osmode`.
    fn crowded_blank_frames_end_snap(ins_at: Vec2, cursor: Vec2, aperture: f64, osmode: u32) -> Option<Vec2> {
        let mut d = Drawing::new_metric();
        for _ in 0..2001 {
            let t = cadcraft_doc::MText {
                insert: Vec3::new(ins_at.x, ins_at.y, 0.0),
                height: 2.5,
                width: 10.0,
                attach: 1,
                rotation: 0.0,
                style: "Standard".into(),
                contents: "  ".into(),
                line_spacing: 1.0,
                line_spacing_exact: false,
                columns: None,
                background: None,
            };
            d.add(&Space::Model, Common::default(), EntityKind::MText(t)).unwrap();
        }
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(cursor.x, cursor.y, 0.0), b: Vec3::new(30.0, cursor.y, 0.0) }))
            .unwrap();
        osnap(&d, &Space::Model, cursor, aperture, osmode, None, false).map(|h| h.point)
    }

    /// An insertion point in a corner of the square probe is farther than the aperture from the
    /// cursor, so snap would never accept it: its frame must not crowd out an END snap.
    #[test]
    fn blank_insertion_points_in_the_probe_corner_do_not_crowd_out_an_end_snap() {
        let cursor = Vec2::new(5.0, -1.0);
        let ap = 0.5;
        let corner = Vec2::new(cursor.x - 0.9 * ap, cursor.y + 0.9 * ap);
        assert!(corner.dist(cursor) > ap, "outside the circle, inside the square probe");
        assert_eq!(crowded_blank_frames_end_snap(corner, cursor, ap, mode::END | mode::INS), Some(cursor));
    }

    /// With INS off a blank MTEXT's insertion point is no snap candidate, even right at the cursor.
    #[test]
    fn blank_insertion_points_with_ins_off_do_not_crowd_out_an_end_snap() {
        let cursor = Vec2::new(5.0, -1.0);
        assert_eq!(crowded_blank_frames_end_snap(cursor, cursor, 0.5, mode::END), Some(cursor));
    }

    /// A blank annotative multileader (text 6 right of its landing, 4 x 2, at 1:2) among 2100 blank
    /// MTEXT frames over the cursor. `block_at` also gives it a block content at that offset from
    /// the landing. Returns the INS snap at `landing + probe` (aperture 0.5).
    fn crowded_blank_mleader_ins(block_at: Option<f64>, probe: Vec2) -> Option<Vec2> {
        let mut s = crate::Session::new();
        let r = s.execute("mleader", &serde_json::json!({ "points": [[0, 0], [20, 0]], "text": "   " })).unwrap();
        let h = cadcraft_doc::Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
        let landing = {
            let d = s.doc_mut().unwrap();
            if block_at.is_some() {
                // A block whose geometry (a line 60 long) covers its base point, at the stored insertion
                // and, drawn at 1:2 about the landing, at the scaled one too.
                let mut blk = cadcraft_doc::Block::new("BLK");
                let line = EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(60.0, 0.0, 0.0) });
                blk.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(1), line));
                d.blocks.insert("BLK".into(), std::sync::Arc::new(blk));
            }
            d.header.set_str("CANNOSCALE", "1:2");
            let half = d.anno_scale("1:2").cloned().unwrap();
            d.modify_entity(h, |e| {
                e.common.anno_scales = vec![half];
                let EntityKind::MLeader(m) = &mut e.kind else { panic!("mleader") };
                let landing = m.landing;
                let t = m.text.as_mut().unwrap();
                t.insert = landing + Vec3::new(6.0, 0.0, 0.0);
                t.width = 4.0;
                t.height = 2.0;
                t.attach = 1;
                t.rotation = 0.0;
                if let Some(x) = block_at {
                    m.block = Some(cadcraft_doc::Insert {
                        block: "BLK".into(),
                        insert: landing + Vec3::new(x, 0.0, 0.0),
                        scale: Vec3::new(1.0, 1.0, 1.0),
                        ..Default::default()
                    });
                }
            })
            .unwrap();
            let EntityKind::MLeader(m) = &d.entity(h).unwrap().kind else { panic!("mleader") };
            m.landing.xy()
        };
        let cursor = landing + probe;
        // Blank frames (10 x 2.5, top-left at the insert) cover the cursor; their inserts do not.
        let d = s.doc_mut().unwrap();
        for _ in 0..2100 {
            let t = cadcraft_doc::MText {
                insert: Vec3::new(cursor.x - 5.0, cursor.y + 1.0, 0.0),
                height: 2.5,
                width: 10.0,
                attach: 1,
                rotation: 0.0,
                style: "Standard".into(),
                contents: "  ".into(),
                line_spacing: 1.0,
                line_spacing_exact: false,
                columns: None,
                background: None,
            };
            d.add(&Space::Model, Common::default(), EntityKind::MText(t)).unwrap();
        }
        osnap(d, &Space::Model, cursor, 0.5, mode::INS, None, false).map(|h| h.point - landing)
    }

    /// An annotative blank multileader keeps its INS snap (the stored, unscaled insertion point)
    /// among thousands of blank frames, and so does its block content.
    #[test]
    fn annotative_blank_mleader_keeps_its_ins_snaps_among_blank_frames() {
        assert_eq!(crowded_blank_mleader_ins(None, Vec2::new(6.1, -0.1)), Some(Vec2::new(6.0, 0.0)), "text");
        assert_eq!(crowded_blank_mleader_ins(Some(30.0), Vec2::new(30.1, -0.1)), Some(Vec2::new(30.0, 0.0)), "block");
    }

    #[test]
    fn intersection() {
        let d = drawing();
        let h = osnap(&d, &Space::Model, Vec2::new(5.2, 0.2), 0.5, mode::INT, None, false).unwrap();
        assert!(h.point.near(Vec2::new(5.0, 0.0), 1e-9));
        assert_eq!(h.name, "Intersection");
    }

    /// Tab cycling sees every snap within the aperture: snap points nearest first (Intersection
    /// favoured), then Nearest on each object, and no snap twice; the first is what `osnap` picks.
    /// On a circle with no base point, its quadrant, then the deferred tangent and the deferred
    /// perpendicular at the same spot.
    #[test]
    fn osnap_all_ranks_every_candidate() {
        let d = drawing();
        let (cursor, modes) = (Vec2::new(5.2, 0.2), mode::END | mode::MID | mode::INT | mode::NEA);
        let all = osnap_all(&d, &Space::Model, cursor, 0.5, modes, None, false);
        // Both lines' midpoints are the intersection point: one Midpoint. Each line has its Nearest.
        assert_eq!(all.iter().map(|h| h.mode).collect::<Vec<_>>(), [mode::INT, mode::MID, mode::NEA, mode::NEA], "{all:?}");
        assert_eq!(all.first().map(|h| h.point), osnap(&d, &Space::Model, cursor, 0.5, modes, None, false).map(|h| h.point));
        let all = osnap_all(&d, &Space::Model, Vec2::new(22.1, 0.1), 0.5, mode::QUA | mode::TAN | mode::PER, None, true);
        let kinds: Vec<(u32, bool)> = all.iter().map(|h| (h.mode, h.deferred.is_some())).collect();
        assert_eq!(kinds, [(mode::QUA, false), (mode::TAN, true), (mode::PER, true)], "{all:?}");
        assert!(osnap_all(&d, &Space::Model, Vec2::new(50.0, 50.0), 0.5, mode::QUA | mode::TAN | mode::PER, None, true).is_empty());
    }

    #[test]
    fn center_quadrant_tangent() {
        let d = drawing();
        assert_eq!(osnap(&d, &Space::Model, Vec2::new(20.1, 0.1), 0.5, mode::CEN, None, false).unwrap().point, Vec2::new(20.0, 0.0));
        assert!(osnap(&d, &Space::Model, Vec2::new(20.0, 2.1), 0.5, mode::QUA, None, false).unwrap().point.near(Vec2::new(20.0, 2.0), 1e-9));
        let t = osnap(&d, &Space::Model, Vec2::new(19.9, 1.9), 1.0, mode::TAN, Some(Vec2::new(10.0, 0.0)), false);
        assert!(t.is_some());
    }

    #[test]
    fn perpendicular_from_base() {
        let d = drawing();
        let h = osnap(&d, &Space::Model, Vec2::new(3.0, 0.2), 0.5, mode::PER, Some(Vec2::new(3.0, 4.0)), false).unwrap();
        assert!(h.point.near(Vec2::new(3.0, 0.0), 1e-9));
    }

    /// #2800: hovering anywhere over the line finds the perpendicular, though its foot (2,0) is
    /// six units from the cursor; it used to snap only within the aperture of the foot.
    #[test]
    fn perpendicular_from_base_anywhere_on_the_line() {
        let d = drawing();
        let h = osnap(&d, &Space::Model, Vec2::new(8.0, 0.1), 0.5, mode::PER, Some(Vec2::new(2.0, 4.0)), false).unwrap();
        assert!(h.point.near(Vec2::new(2.0, 0.0), 1e-9), "{h:?}");
        assert_eq!(h.mode, mode::PER);
    }

    /// #2800: the tangent point is found from anywhere on the circle; of its two tangent points
    /// from the base, the one nearer the cursor.
    #[test]
    fn tangent_from_base_anywhere_on_the_circle() {
        let d = drawing();
        // From (30,0), 10 from the centre (20,0) of the radius-2 circle: the tangent points are
        // at cos = 2/10 from the line to the base, (20.4, ±1.9596).
        let upper = Vec2::new(20.4, 2.0 * (1.0f64 - 0.04).sqrt());
        let on_circle = Vec2::new(20.0 - 2.0 * std::f64::consts::FRAC_1_SQRT_2, 2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let h = osnap(&d, &Space::Model, on_circle, 0.5, mode::TAN, Some(Vec2::new(30.0, 0.0)), false).unwrap();
        assert!(h.point.near(upper, 1e-9), "{h:?}");
        let mirrored = Vec2::new(on_circle.x, -on_circle.y);
        let h = osnap(&d, &Space::Model, mirrored, 0.5, mode::TAN, Some(Vec2::new(30.0, 0.0)), false).unwrap();
        assert!(h.point.near(Vec2::new(upper.x, -upper.y), 1e-9), "{h:?}");
    }

    /// A circle offers both perpendicular points from the base, so a pick on its far side snaps
    /// there, not to the near side across the circle (CodeRabbit on #2825).
    #[test]
    fn perpendicular_from_base_on_a_circle_takes_the_side_under_the_cursor() {
        let d = drawing();
        // The circle at (20,0), radius 2, seen from (30,0): perpendicular at (22,0) and (18,0).
        let base = Some(Vec2::new(30.0, 0.0));
        let far = osnap(&d, &Space::Model, Vec2::new(18.1, 0.1), 0.5, mode::PER, base, false).unwrap();
        assert!(far.point.near(Vec2::new(18.0, 0.0), 1e-9), "{far:?}");
        // Away from both points, at (19, √3) on the circle: 2 from (18,0) and √12 from (22,0).
        let top = osnap(&d, &Space::Model, Vec2::new(19.0, 3.0f64.sqrt()), 0.5, mode::PER, base, false).unwrap();
        assert!(top.point.near(Vec2::new(18.0, 0.0), 1e-9), "{top:?}");
        let near = osnap(&d, &Space::Model, Vec2::new(21.9, 0.1), 0.5, mode::PER, base, false).unwrap();
        assert!(near.point.near(Vec2::new(22.0, 0.0), 1e-9), "{near:?}");
    }

    /// With several objects under the aperture, the one nearest the cursor gives the
    /// perpendicular, even when another object's foot is nearer.
    #[test]
    fn perpendicular_from_base_takes_the_object_nearest_the_cursor() {
        let d = drawing();
        // 0.4 above the horizontal line and 0.2 right of the vertical one: the vertical line wins,
        // with its foot (5,4) farther from the cursor than the horizontal line's (2,0).
        let h = osnap(&d, &Space::Model, Vec2::new(5.2, 0.4), 0.5, mode::PER, Some(Vec2::new(2.0, 4.0)), false).unwrap();
        assert!(h.point.near(Vec2::new(5.0, 4.0), 1e-9), "{h:?}");
    }

    /// A snap point under the cursor still beats a perpendicular whose foot is away from it, and
    /// an object outside the aperture gives none, though its box is near.
    #[test]
    fn perpendicular_from_base_yields_to_points_under_the_cursor() {
        let d = drawing();
        let base = Some(Vec2::new(2.0, 4.0));
        let h = osnap(&d, &Space::Model, Vec2::new(9.9, 0.05), 0.5, mode::END | mode::PER, base, false).unwrap();
        assert_eq!((h.point, h.mode), (Vec2::new(10.0, 0.0), mode::END));
        assert!(osnap(&d, &Space::Model, Vec2::new(8.0, 0.7), 0.5, mode::PER, base, false).is_none());
    }

    #[test]
    fn ortho_and_polar() {
        assert_eq!(ortho(Vec2::ZERO, Vec2::new(5.0, 1.0)), Vec2::new(5.0, 0.0));
        assert_eq!(ortho(Vec2::ZERO, Vec2::new(1.0, 5.0)), Vec2::new(0.0, 5.0));
        let (p, a) = polar(Vec2::ZERO, Vec2::new(5.0, 5.1), 45f64.to_radians(), 3f64.to_radians()).unwrap();
        assert!((a - PI / 4.0).abs() < 1e-12);
        assert!((p.x - p.y).abs() < 1e-9);
        assert_eq!(grid_snap(Vec2::new(0.74, 1.26), Vec2::new(0.5, 0.5), Vec2::ZERO, 0.0), Vec2::new(0.5, 1.5));
    }

    #[test]
    fn off_bit_disables() {
        let d = drawing();
        assert!(osnap(&d, &Space::Model, Vec2::new(9.8, 0.1), 0.5, mode::END | mode::OFF, None, false).is_none());
    }

    /// Distance from `c` to the infinite line through `p` and `q`.
    fn line_dist(c: Vec2, p: Vec2, q: Vec2) -> f64 {
        ((q - p).cross(c - p) / p.dist(q)).abs()
    }

    fn tan(center: (f64, f64), radius: f64, at: (f64, f64)) -> LineEnd {
        let curve = SnapCurve::Circle { center: Vec2::new(center.0, center.1), radius };
        LineEnd::Deferred(Deferred { mode: mode::TAN, curve, at: Vec2::new(at.0, at.1) })
    }

    fn pt(x: f64, y: f64) -> LineEnd {
        LineEnd::Point(Vec2::new(x, y))
    }

    #[test]
    fn deferred_tangent_without_base() {
        let d = drawing();
        let at = Vec2::new(20.0, 2.1);
        // Without a base, tangent snaps only as deferred, and only where the prompt resolves it.
        assert!(osnap(&d, &Space::Model, at, 0.5, mode::TAN, None, false).is_none());
        let h = osnap(&d, &Space::Model, at, 0.5, mode::TAN, None, true).unwrap();
        assert_eq!((h.mode, h.name), (mode::TAN, "Deferred Tangent"));
        assert!(h.point.near(Vec2::new(20.0, 2.0), 1e-9));
        let df = h.deferred.unwrap();
        assert_eq!(df.curve, SnapCurve::Circle { center: Vec2::new(20.0, 0.0), radius: 2.0 });
        assert_eq!(h.input(), crate::Input::Deferred(df));
        // With a base it is an ordinary tangent, unless the prompt resolves it (CIRCLE's radius).
        let t = osnap(&d, &Space::Model, Vec2::new(19.9, 1.9), 1.0, mode::TAN, Some(Vec2::new(10.0, 0.0)), false).unwrap();
        assert!(t.deferred.is_none() && t.name == "Tangent");
        let t = osnap(&d, &Space::Model, at, 0.5, mode::TAN, Some(Vec2::new(10.0, 0.0)), true).unwrap();
        assert_eq!(t.name, "Deferred Tangent");
        // A perpendicular from the base is still resolved from it.
        let p = osnap(&d, &Space::Model, Vec2::new(2.0, 0.2), 0.5, mode::PER, Some(Vec2::new(2.0, 5.0)), true).unwrap();
        assert!(p.deferred.is_none() && p.point.near(Vec2::new(2.0, 0.0), 1e-9));
        // A specific snap still wins over a deferred one.
        let q = osnap(&d, &Space::Model, at, 0.5, mode::TAN | mode::QUA, None, true).unwrap();
        assert_eq!(q.mode, mode::QUA);
        // Deferred perpendicular on a line.
        let p = osnap(&d, &Space::Model, Vec2::new(2.0, 0.2), 0.5, mode::PER, None, true).unwrap();
        assert_eq!(p.name, "Deferred Perpendicular");
        assert!(p.point.near(Vec2::new(2.0, 0.0), 1e-9));
    }

    #[test]
    fn resolve_tangent_to_free_point() {
        let (a, b) = resolve_deferred(tan((0.0, 0.0), 5.0, (0.0, 5.0)), pt(20.0, 5.0)).unwrap();
        assert!(b.near(Vec2::new(20.0, 5.0), 1e-12));
        assert!((a.len() - 5.0).abs() < 1e-9 && (line_dist(Vec2::ZERO, a, b) - 5.0).abs() < 1e-9);
        assert!(a.y > 0.0, "the tangent point nearest the pick wins");
        let (a2, _) = resolve_deferred(tan((0.0, 0.0), 5.0, (0.0, -5.0)), pt(20.0, 5.0)).unwrap();
        assert!(a2.y < 0.0);
        // Order of the ends is kept.
        let (p, q) = resolve_deferred(pt(20.0, 5.0), tan((0.0, 0.0), 5.0, (0.0, 5.0))).unwrap();
        assert!(p.near(Vec2::new(20.0, 5.0), 1e-12) && q.near(a, 1e-12));
    }

    #[test]
    fn resolve_belt_tangent_between_circles() {
        let (c1, r1, c2, r2) = (Vec2::ZERO, 10.0, Vec2::new(30.0, 0.0), 4.0);
        // Both picked on top: the outer (belt) tangent above.
        let (a, b) = resolve_deferred(tan((0.0, 0.0), r1, (0.0, 10.0)), tan((30.0, 0.0), r2, (30.0, 4.0))).unwrap();
        assert!((line_dist(c1, a, b) - r1).abs() < 1e-9 && (line_dist(c2, a, b) - r2).abs() < 1e-9);
        assert!((a.dist(c1) - r1).abs() < 1e-9 && (b.dist(c2) - r2).abs() < 1e-9);
        assert!(a.y > 0.0 && b.y > 0.0);
        // Top of one, bottom of the other: the crossed (inner) tangent.
        let (a, b) = resolve_deferred(tan((0.0, 0.0), r1, (0.0, 10.0)), tan((30.0, 0.0), r2, (30.0, -4.0))).unwrap();
        assert!((line_dist(c1, a, b) - r1).abs() < 1e-9 && (line_dist(c2, a, b) - r2).abs() < 1e-9);
        assert!(a.y > 0.0 && b.y < 0.0);
    }

    #[test]
    fn resolve_perpendicular_cases() {
        let per_line = |a: (f64, f64), b: (f64, f64), at: (f64, f64)| {
            let curve = SnapCurve::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
            LineEnd::Deferred(Deferred { mode: mode::PER, curve, at: Vec2::new(at.0, at.1) })
        };
        // Perpendicular from a free point onto a line (its extension counts).
        let (a, b) = resolve_deferred(per_line((0.0, 0.0), (10.0, 0.0), (5.0, 0.0)), pt(15.0, 7.0)).unwrap();
        assert!(a.near(Vec2::new(15.0, 0.0), 1e-9) && b.near(Vec2::new(15.0, 7.0), 1e-12));
        // Tangent to a circle and perpendicular to a line: runs along the line's normal.
        let (a, b) = resolve_deferred(tan((0.0, 10.0), 2.0, (2.0, 10.0)), per_line((0.0, 0.0), (10.0, 0.0), (2.0, 0.0))).unwrap();
        assert!(a.near(Vec2::new(2.0, 10.0), 1e-9) && b.near(Vec2::new(2.0, 0.0), 1e-9));
        // Non-parallel lines have no common perpendicular.
        assert!(resolve_deferred(per_line((0.0, 0.0), (10.0, 0.0), (1.0, 0.0)), per_line((0.0, 0.0), (0.0, 10.0), (0.0, 1.0))).is_none());
    }

    #[test]
    fn resolve_degenerate_input_is_none_not_panic() {
        // Point inside (or on) the circle: no tangent.
        assert!(resolve_deferred(tan((0.0, 0.0), 5.0, (0.0, 5.0)), pt(1.0, 1.0)).is_none());
        assert!(resolve_deferred(tan((0.0, 0.0), 5.0, (0.0, 5.0)), pt(5.0, 0.0)).is_none());
        // Concentric or nested circles: no common tangent.
        assert!(resolve_deferred(tan((0.0, 0.0), 5.0, (0.0, 5.0)), tan((0.0, 0.0), 2.0, (0.0, 2.0))).is_none());
        assert!(resolve_deferred(tan((0.0, 0.0), 5.0, (0.0, 5.0)), tan((1.0, 0.0), 2.0, (1.0, 2.0))).is_none());
        // Same circle twice.
        assert!(resolve_deferred(tan((0.0, 0.0), 5.0, (0.0, 5.0)), tan((0.0, 0.0), 5.0, (0.0, -5.0))).is_none());
        // Zero radius: degenerates to a line through the point, without panicking.
        let _ = resolve_deferred(tan((0.0, 0.0), 0.0, (0.0, 0.0)), pt(10.0, 0.0));
        let _ = resolve_deferred(tan((0.0, 0.0), 0.0, (0.0, 0.0)), tan((10.0, 0.0), 0.0, (10.0, 0.0)));
        // Non-finite and huge numbers.
        for v in [f64::NAN, f64::INFINITY, -f64::INFINITY, 1e308, -1e308] {
            let _ = resolve_deferred(tan((v, 0.0), 5.0, (0.0, 5.0)), pt(20.0, v));
            let _ = resolve_deferred(tan((0.0, 0.0), v, (v, 5.0)), tan((v, v), 2.0, (0.0, v)));
            let r = resolve_deferred(tan((0.0, 0.0), 5.0, (0.0, 5.0)), pt(v, 0.0));
            assert!(r.is_none_or(|(a, b)| a.is_finite() && b.is_finite()));
        }
        // A degenerate line can't be perpendicular to anything.
        let curve = SnapCurve::Line { a: Vec2::ZERO, b: Vec2::ZERO };
        assert!(resolve_deferred(LineEnd::Deferred(Deferred { mode: mode::PER, curve, at: Vec2::ZERO }), pt(3.0, 3.0)).is_none());
        // Tangent to a line is meaningless.
        let curve = SnapCurve::Line { a: Vec2::ZERO, b: Vec2::X };
        assert!(resolve_deferred(LineEnd::Deferred(Deferred { mode: mode::TAN, curve, at: Vec2::ZERO }), pt(3.0, 3.0)).is_none());
    }

    /// A drawing with one arc: center (20,0), radius 2, swept CCW from 0° to 90° (the first
    /// quadrant only, so the rest of its circle is the gap).
    fn arc_drawing() -> Drawing {
        let mut d = Drawing::new_imperial();
        d.add(
            &Space::Model,
            Common::default(),
            EntityKind::Arc(cadcraft_doc::Arc { center: Vec3::new(20.0, 0.0, 0.0), radius: 2.0, start: 0.0, end: std::f64::consts::FRAC_PI_2 }),
        )
        .unwrap();
        d
    }

    fn on_arc(p: Vec2) -> bool {
        let a = Vec2::new(20.0, 0.0).angle_to(p);
        cadcraft_geom::angle_in_sweep(a, 0.0, std::f64::consts::FRAC_PI_2) && (p.dist(Vec2::new(20.0, 0.0)) - 2.0).abs() < 1e-9
    }

    #[test]
    fn arc_tangent_only_on_the_arc_not_its_circle() {
        let d = arc_drawing();
        // From (20,5), the circle's tangents touch at about ±23.6° from the vertical through the
        // center: one lands at 90+23.6 = 113.6° (the gap), the other at 90-23.6 = 66.4° (on the
        // arc). Only the one on the arc may snap.
        let base = Some(Vec2::new(20.0, 5.0));
        let t = osnap(&d, &Space::Model, Vec2::new(20.0 + 2.0, 0.0), 8.0, mode::TAN, base, false).expect("the arc's tangent");
        assert!(on_arc(t.point), "tangent must lie on the arc, got {:?}", t.point);
        // The other solution is on the circle but off the arc, so it is not offered.
        let off = Vec2::polar(Vec2::new(20.0, 0.0), 2.0, 113.6f64.to_radians());
        assert!(!on_arc(off));
        let none = osnap(&d, &Space::Model, off, 0.05, mode::TAN, base, false);
        assert!(none.is_none(), "a tangent in the arc's gap must not snap, got {none:?}");
    }

    #[test]
    fn arc_perpendicular_clamps_to_the_arc() {
        let d = arc_drawing();
        // The foot of the perpendicular from below lands at 270°, in the gap. The opposite
        // antipode at (20,2) is on the arc. The cursor is 5 units away from it, so the aperture
        // is a little larger to keep the distance test off the boundary.
        let h = osnap(&d, &Space::Model, Vec2::new(20.0, -3.0), 5.5, mode::PER, Some(Vec2::new(20.0, -6.0)), false)
            .expect("the perpendicular on the arc");
        assert!(on_arc(h.point), "perpendicular must stay on the arc, got {:?}", h.point);
        assert!(h.point.near(Vec2::new(20.0, 2.0), 1e-9), "the opposite antipode on the arc, got {:?}", h.point);
    }

    #[test]
    fn arc_deferred_tangent_keeps_its_sweep() {
        let d = arc_drawing();
        let at = Vec2::polar(Vec2::new(20.0, 0.0), 2.0, 45f64.to_radians());
        let h = osnap(&d, &Space::Model, at, 0.5, mode::TAN, None, true).expect("deferred tangent on the arc");
        assert_eq!((h.mode, h.name), (mode::TAN, "Deferred Tangent"));
        let df = h.deferred.unwrap();
        // The sweep travels with the curve, so a later solve stays on the arc.
        assert!(matches!(df.curve, SnapCurve::Arc { .. }), "the arc's sweep must be kept: {:?}", df.curve);
        // A deferred tangent solves to a point on the arc, not into its gap.
        let solved = resolve_deferred(LineEnd::Deferred(df), pt(10.0, 10.0)).expect("a tangent from (10,10)");
        // "In the order given": the deferred end solves first.
        assert!(on_arc(solved.0), "resolved tangent must lie on the arc, got {:?}", solved.0);
    }

    #[test]
    fn deferred_tangent_pairs_with_arcs() {
        // The arc is the top half of a circle at (0,0) r=5.
        let arc = SnapCurve::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, end: std::f64::consts::PI };
        // The circle is at (10,0) r=5.
        let circle = SnapCurve::Circle { center: Vec2::new(10.0, 0.0), radius: 5.0 };

        let d_arc = Deferred { mode: mode::TAN, curve: arc, at: Vec2::new(0.0, 5.0) };
        let d_circle = Deferred { mode: mode::TAN, curve: circle, at: Vec2::new(10.0, 5.0) };

        // Common tangents of the carrier circles: two outer (y=5 and y=-5) and two inner.
        // The y=-5 tangent touches the arc's circle at (0,-5), which is in the gap.
        // The y=5 tangent touches at (0,5), on the arc.
        // The inner tangents touch the left circle at angles that are also not on the top half.
        // Only the y=5 solution survives the arc's sweep.
        let solved = resolve_deferred(LineEnd::Deferred(d_arc), LineEnd::Deferred(d_circle)).unwrap();
        assert!(solved.0.near(Vec2::new(0.0, 5.0), 1e-9), "expected the belt tangent on the top arc, got {:?}", solved.0);
        assert!(solved.1.near(Vec2::new(10.0, 5.0), 1e-9));
    }
}
