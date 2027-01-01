//! The height a hatch is made at: that of the objects its boundary was traced along.
//!
//! A loop knows the drawing's objects it came from. For a block reference that is not enough: its
//! insertion point says nothing of the height its contents are drawn at, which the block's base
//! point, the Z scale and the objects themselves decide. So the objects inside it that the loop
//! runs along are found again, and theirs are the heights that count.

use std::cell::RefCell;
use std::collections::BTreeMap;

use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, HatchLoop, ViewportBounds};
use cadcraft_geom::{Bounds2, Line, Mat3, Polyline, Vec2};

use super::{candidate_extents, dedup_loops, object_polys, outline_tol, trace_tol};
use crate::Session;
use crate::cmd::props::{common_elevation, elevation_of, shared_z};
use crate::snap::{Budget, Clips, Inside, block_leaves, plan_z};

/// Objects gone through in one block reference. A loop is traced along what a reference draws,
/// however much that is, so this is far above a snap's limit.
const MAX_LEAVES: usize = 1_000_000;

/// The heights of the hatches of `groups` of loops: for each, the one the objects its loops were
/// traced along share, in the drawing's coordinates, else the one the drawing's own objects behind
/// them share, else 0. Each block reference is gone through once, for all the loops.
pub(super) fn heights(s: &Session, groups: &[Vec<HatchLoop>]) -> Vec<f64> {
    let Some(d) = s.try_doc() else { return vec![0.0; groups.len()] };
    let own = |ls: &[HatchLoop]| common_elevation(d, ls.iter().flat_map(|l| l.sources.iter().copied()));
    let is_insert = |h: &Handle| matches!(d.entity(*h).map(|e| &e.kind), Some(EntityKind::Insert(_)));
    if !groups.iter().flatten().flat_map(|l| &l.sources).any(is_insert) {
        return groups.iter().map(|g| own(g).unwrap_or(0.0)).collect();
    }
    // As the loops were traced: without what the active viewport freezes.
    let ext = candidate_extents(d, &s.space(), s.viewport_frozen(), None, None);
    let mut edges: Vec<Edges> = Vec::new();
    // The loops in `edges` that came from each object.
    let mut of: BTreeMap<Handle, Vec<usize>> = BTreeMap::new();
    for l in groups.iter().flatten().filter(|l| l.sources.iter().any(is_insert)) {
        l.sources.iter().for_each(|h| of.entry(*h).or_default().push(edges.len()));
        edges.push(Edges::new(l, outline_tol(ext), trace_tol(ext)));
    }
    for (h, loops) in &of {
        if let Some(e) = d.entity(*h) {
            trace(s, d, e, loops, &mut edges, ext);
        }
    }
    let mut traced = edges.into_iter();
    groups
        .iter()
        .map(|g| {
            // As without a block, when there is none.
            if !g.iter().flat_map(|l| &l.sources).any(is_insert) {
                return own(g).unwrap_or(0.0);
            }
            // Every loop takes its own from `traced`, also after one without a height.
            let zs: Vec<Option<f64>> = g
                .iter()
                .map(|l| if l.sources.iter().any(is_insert) { traced.next().and_then(Edges::height) } else { own(std::slice::from_ref(l)) })
                .collect();
            zs.into_iter().collect::<Option<Vec<_>>>().and_then(shared_z).or_else(|| own(g)).unwrap_or(0.0)
        })
        .collect()
}

/// Notes what the drawing's object `e` has along those of `edges` that `loops` names.
fn trace(s: &Session, d: &Drawing, e: &Entity, loops: &[usize], edges: &mut [Edges], ext: Bounds2) {
    let tol = outline_tol(ext);
    let frozen = s.viewport_frozen();
    let mut view = ViewportBounds::new(frozen);
    // An annotative reference is traced at the scale it is drawn at.
    let shown = cadcraft_doc::is_annotative(e).then(|| d.anno_shown(e));
    let EntityKind::Insert(ins) = shown.as_ref().unwrap_or(&e.kind) else {
        let z = height_of(e);
        let polys = object_polys(d, e, &mut view, tol, ext);
        for i in loops {
            if let Some(x) = edges.get_mut(*i) {
                polys.iter().for_each(|p| x.along(p, z, false));
            }
        }
        return;
    };
    let mut budget = Budget::new(MAX_LEAVES);
    block_leaves(
        d,
        ins,
        &e.common.layer,
        &Mat3::IDENTITY,
        plan_z(&e.common, ins, (0.0, 1.0)),
        0,
        &mut budget,
        Inside::clipped(frozen),
        &mut |be, m, z, leaf| {
            let fill = match &be.kind {
                EntityKind::Hatch(h) => h.solid,
                k => matches!(k, EntityKind::Solid(_) | EntityKind::Trace(_)),
            };
            if !fill && matches!(be.kind, EntityKind::Hatch(_) | EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::Dimension(_)) {
                return;
            }
            let b = view.entity_bounds(d, be);
            // An XLINE or a RAY has no bounds, and may lie along any loop.
            let infinite = crate::select::is_infinite(be);
            if b.is_empty() && !infinite {
                return;
            }
            let b = Bounds2::from_points(b.corners().map(|c| m.apply(c)));
            let mut polys: Option<Vec<Vec<Vec2>>> = None;
            let z = height_of(be).zip(z).map(|(h, (z0, zs))| z0 + zs * h);
            for i in loops {
                let Some(x) = edges.get_mut(*i).filter(|x| infinite || x.bounds.intersects(&b)) else { continue };
                let polys = polys.get_or_insert_with(|| {
                    if matches!(leaf.clips, Clips::Cut(..)) {
                        return crate::select::clipped_polylines(d, be, tol, frozen, *m, &leaf);
                    }
                    if infinite {
                        // Placed first: it is cut to the extents, which are the drawing's.
                        let mut placed = be.clone();
                        placed.kind.transform(m);
                        return object_polys(d, &placed, &mut view, tol, ext);
                    }
                    let tol = tol / m.apply_vec(Vec2::X).len().max(m.apply_vec(Vec2::Y).len()).max(1e-12);
                    let mut ps = if fill || is_wide(be) {
                        // A reference is traced along what it draws: the sides of a wide polyline,
                        // the outline of a fill.
                        let mut drawn = be.clone();
                        if drawn.common.layer == "0" {
                            drawn.common.layer.clone_from(&e.common.layer);
                        }
                        crate::select::drawn_polylines(d, &drawn, tol, frozen)
                    } else {
                        object_polys(d, be, &mut view, tol, ext)
                    };
                    ps.iter_mut().flatten().for_each(|p| *p = m.apply(*p));
                    ps
                });
                polys.iter().for_each(|p| x.along(p, z, fill));
            }
        },
    );
    // An object not reached may lie along a loop too.
    if budget.spent() {
        for i in loops {
            if let Some(x) = edges.get_mut(*i) {
                x.complete = false;
            }
        }
    }
}

/// The height `e` lies at, where it is flat and known: also that of a level XLINE or RAY, which has no elevation to set.
fn height_of(e: &Entity) -> Option<f64> {
    match &e.kind {
        EntityKind::XLine(x) | EntityKind::Ray(x) => (x.dir.z.abs() <= 1e-9 * x.dir.len()).then_some(x.base.z),
        _ => elevation_of(e).flatten(),
    }
}

fn is_wide(e: &Entity) -> bool {
    matches!(&e.kind, EntityKind::LwPolyline(p) if p.const_width > 0.0 || p.vertices.iter().any(|v| v.start_width > 0.0 || v.end_width > 0.0))
}

/// The heights of the hatches a command's preview shows, kept until the drawing changes or they
/// are cleared: a preview is drawn again at each move of the cursor.
#[derive(Default)]
pub(super) struct Shown(RefCell<Option<Kept>>);

/// The drawing and its revision, and the heights worked out in it.
type Kept = ((u64, u64), Vec<f64>);

impl Shown {
    pub(super) fn clear(&mut self) {
        *self.0.get_mut() = None;
    }

    /// [`heights`] of the hatches that will be made of `groups`, with their repeated loops merged.
    pub(super) fn heights(&self, s: &Session, groups: &[Vec<HatchLoop>]) -> Vec<f64> {
        let now = s.state().map_or((0, 0), |st| (st.uid, st.revision));
        let mut kept = self.0.borrow_mut();
        match &*kept {
            Some((at, zs)) if *at == now => zs.clone(),
            _ => {
                let mut groups = groups.to_vec();
                groups.iter_mut().for_each(dedup_loops);
                kept.insert((now, heights(s, &groups))).1.clone()
            }
        }
    }
}

/// An object an edge may lie on: how far it passes from the edge, and its height where known.
type Found = (f64, Option<f64>);

/// A point on an edge of a loop, and what passes there.
struct OnEdge {
    at: Vec2,
    dir: Vec2,
    found: Vec<Found>,
    /// Fills (a solid hatch, SOLID, TRACE), which count only where nothing else passes: one inside walls has their
    /// outline, often at a height of its own.
    fills: Vec<Found>,
}

/// The edges of a loop, each by a point on it, with the objects found along them.
struct Edges {
    /// Ordered by X.
    points: Vec<OnEdge>,
    /// Whether everything that may lie along the loop was gone through.
    complete: bool,
    bounds: Bounds2,
    /// How far a flattened curve may lie from the loop.
    tol: f64,
    /// Objects this much farther than the nearest one lie on the edge as well.
    same: f64,
}

impl Edges {
    fn new(l: &HatchLoop, tol: f64, same: f64) -> Self {
        let mut pts = Polyline { vertices: l.vertices.clone(), closed: true }.tessellate(tol);
        pts.extend(pts.first().copied());
        // Off the middle, where another object is likelier to end.
        let mut points: Vec<_> = pts
            .windows(2)
            .filter_map(|w| match w {
                [a, b] if a.is_finite() && b.is_finite() && a.dist(*b) > same => {
                    Some(OnEdge { at: a.lerp(*b, 0.381), dir: (*b - *a).normalized(), found: Vec::new(), fills: Vec::new() })
                }
                _ => None,
            })
            .collect();
        points.sort_by(|a, b| a.at.x.total_cmp(&b.at.x));
        let bounds = Bounds2::from_points(points.iter().map(|p| p.at)).expand(tol);
        Edges { points, complete: true, bounds, tol, same }
    }

    /// Notes an object at height `z` (a solid `fill` or not), one of whose outlines is `pts`, at the edges it runs along.
    fn along(&mut self, pts: &[Vec2], z: Option<f64>, fill: bool) {
        for w in pts.windows(2) {
            let &[a, b] = w else { continue };
            if !a.is_finite() || !b.is_finite() || a == b {
                continue;
            }
            let (line, dir) = (Line { a, b }, (b - a).normalized());
            let (from, to) = (a.x.min(b.x) - self.tol, a.x.max(b.x) + self.tol);
            let first = self.points.partition_point(|p| p.at.x < from);
            for p in self.points.iter_mut().skip(first).take_while(|p| p.at.x <= to) {
                let dist = line.dist(p.at);
                let found = if fill { &mut p.fills } else { &mut p.found };
                // One that only crosses the edge there doesn't bound it.
                if dist <= self.tol && p.dir.dot(dir).abs() > 0.7 && found.iter().all(|f| dist <= f.0 + self.same) {
                    found.retain(|f| f.0 <= dist + self.same);
                    if !found.contains(&(dist, z)) {
                        found.push((dist, z));
                    }
                }
            }
        }
    }

    /// The height all the objects along the edges share.
    fn height(self) -> Option<f64> {
        if !self.complete {
            return None;
        }
        let zs = self.points.into_iter().flat_map(|p| if p.found.is_empty() { p.fills } else { p.found }).map(|f| f.1).collect::<Option<Vec<_>>>()?;
        if zs.is_empty() { None } else { shared_z(zs) }
    }
}
