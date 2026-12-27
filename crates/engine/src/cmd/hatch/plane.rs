//! The height a hatch is made at: that of the objects its boundary was traced along.
//!
//! A loop knows the drawing's objects it came from. For a block reference that is not enough: its
//! insertion point says nothing of the height its contents are drawn at, which the block's base
//! point, the Z scale and the objects themselves decide. So the objects inside it that the loop
//! runs along are found again, and theirs are the heights that count.

use cadcraft_doc::{Drawing, Entity, EntityKind, HatchLoop, ViewportBounds};
use cadcraft_geom::{Bounds2, Line, Mat3, Polyline, Vec2};

use super::{object_polys, outline_tol, trace_tol};
use crate::Session;
use crate::cmd::props::{common_elevation, elevation_of, shared_z};
use crate::snap::{Budget, Inside, block_leaves, plan_z};

/// Objects inside block references gone through for one loop. A loop is traced along what a
/// reference draws, however much that is, so this is far above a snap's limit.
const MAX_LEAVES: usize = 1_000_000;

/// The height of a hatch of `loops`: the one the objects they were traced along share, in the
/// drawing's coordinates, else the one the drawing's own objects behind them share, else 0.
pub(super) fn height(s: &Session, loops: &[HatchLoop]) -> f64 {
    let Some(d) = s.try_doc() else { return 0.0 };
    let traced = loops.iter().map(|l| loop_height(s, d, l)).collect::<Option<Vec<_>>>().and_then(shared_z);
    traced.or_else(|| common_elevation(d, loops.iter().flat_map(|l| l.sources.iter().copied()))).unwrap_or(0.0)
}

/// The height of the objects `l` was traced along; `None` when they share none or it isn't known.
fn loop_height(s: &Session, d: &Drawing, l: &HatchLoop) -> Option<f64> {
    let sources: Vec<&Entity> = l.sources.iter().filter_map(|h| d.entity(*h).map(|e| &**e)).collect();
    if !sources.iter().any(|e| matches!(e.kind, EntityKind::Insert(_))) {
        return common_elevation(d, l.sources.iter().copied());
    }
    let ext = d.extents(&s.space());
    let mut edges = Edges::new(l, outline_tol(ext), trace_tol(ext));
    let frozen = s.viewport_frozen();
    let mut view = ViewportBounds::new(frozen);
    let mut budget = Budget::new(MAX_LEAVES);
    for e in sources {
        if let EntityKind::Insert(ins) = &e.kind {
            let z = plan_z(&e.common, ins, (0.0, 1.0));
            block_leaves(d, ins, &e.common.layer, &Mat3::IDENTITY, z, 0, &mut budget, Inside::drawn(frozen), &mut |be, m, z| {
                // What [`super::outlines`] doesn't take as a boundary.
                if matches!(be.kind, EntityKind::Hatch(_) | EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::Dimension(_)) {
                    return;
                }
                let b = view.entity_bounds(d, be);
                if b.is_empty() || !edges.near(&Bounds2::from_points(b.corners().map(|c| m.apply(c)))) {
                    return;
                }
                let size = m.apply_vec(Vec2::X).len().max(m.apply_vec(Vec2::Y).len()).max(1e-12);
                let z = elevation_of(be).flatten().zip(z).map(|(h, (z0, zs))| z0 + zs * h);
                for poly in object_polys(d, be, &mut view, edges.tol / size, ext) {
                    edges.along(poly.into_iter().map(|p| m.apply(p)), z);
                }
            });
        } else {
            let z = elevation_of(e).flatten();
            for poly in object_polys(d, e, &mut view, edges.tol, ext) {
                edges.along(poly, z);
            }
        }
    }
    edges.height()
}

/// An object an edge may lie on: how far it passes from the edge, and its height where known.
type Found = (f64, Option<f64>);

/// The edges of a loop, each by a point on it, with the objects found along them.
struct Edges {
    /// The point, the edge's direction and what passes there, ordered by the point's X.
    points: Vec<(Vec2, Vec2, Vec<Found>)>,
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
                [a, b] if a.is_finite() && b.is_finite() && a.dist(*b) > same => Some((a.lerp(*b, 0.381), (*b - *a).normalized(), Vec::new())),
                _ => None,
            })
            .collect();
        points.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        let bounds = Bounds2::from_points(points.iter().map(|p| p.0)).expand(tol);
        Edges { points, bounds, tol, same }
    }

    fn near(&self, b: &Bounds2) -> bool {
        self.bounds.intersects(b)
    }

    /// Notes an object at height `z`, one of whose outlines is `poly`, at the edges it runs along.
    fn along(&mut self, poly: impl IntoIterator<Item = Vec2>, z: Option<f64>) {
        let pts: Vec<Vec2> = poly.into_iter().collect();
        for w in pts.windows(2) {
            let &[a, b] = w else { continue };
            if !a.is_finite() || !b.is_finite() || a == b {
                continue;
            }
            let (line, dir) = (Line { a, b }, (b - a).normalized());
            let (from, to) = (a.x.min(b.x) - self.tol, a.x.max(b.x) + self.tol);
            let first = self.points.partition_point(|p| p.0.x < from);
            for (p, edge, found) in self.points.iter_mut().skip(first).take_while(|p| p.0.x <= to) {
                let dist = line.dist(*p);
                // One that only crosses the edge there doesn't bound it.
                if dist <= self.tol && edge.dot(dir).abs() > 0.7 && found.iter().all(|f| dist <= f.0 + self.same) {
                    found.retain(|f| f.0 <= dist + self.same);
                    found.push((dist, z));
                }
            }
        }
    }

    /// The height all the objects along the edges share.
    fn height(self) -> Option<f64> {
        let zs = self.points.into_iter().flat_map(|p| p.2).map(|f| f.1).collect::<Option<Vec<_>>>()?;
        if zs.is_empty() { None } else { shared_z(zs) }
    }
}
