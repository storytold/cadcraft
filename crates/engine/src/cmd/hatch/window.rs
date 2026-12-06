//! The boundary around a pick point in a large drawing (#1014).
//!
//! The boundary search (`region::boundary_at_gap`) refuses more than
//! [`region::MAX_SEGMENTS`] segments, so feeding it every curve of a large drawing found no
//! boundary anywhere. Here it gets only the curves with a segment in a square window around
//! the point, and the window doubles until the boundary found is *settled*: nothing outside the
//! window can change it. The last try is the whole space, the search as it was. The first
//! window is a fraction of the space's size; when one far curve makes that window take in more
//! than the cap, it is halved until it doesn't, and smaller windows go first.
//!
//! Why a settled boundary is the one the whole-space search finds:
//!
//! - A curve outside the window has its whole outline outside it, so it lies farther than
//!   `reach` (gap + twice the flattening tolerance + twice the vertex tolerance) from the
//!   boundary's bounding box. It can't cross the boundary or an island, share a vertex with
//!   them, lie inside them, be pulled onto them by `snap_ends` (at most the flattening
//!   tolerance) or be bridged to them (at most `gap`). A curve inside the window is searched
//!   whole, never clipped. So the face around the point and its islands are the same faces in
//!   both graphs, and the ray from the point meets the same edges before the boundary's.
//! - `snap_ends` also pulls an open end of a searched curve onto the nearest curve within the
//!   flattening tolerance, which may be outside the window, and that turns the end's segment.
//!   Where an end lands, it inserts a vertex, and only the piece past the last vertex inserted
//!   on an end segment turns with the end. So a boundary is settled only when, for every end
//!   segment of a searched curve near it (or, with a gap tolerance, near the ends whose bridges
//!   can reach it, below), no curve outside the window is within twice that reach of the end,
//!   and, when the end moves, of the segment. Then the end goes to the same
//!   place in both searches, no end of a curve outside lands on the segment, and an end of a
//!   searched curve that could land on it is too far from the curves outside to go elsewhere.
//! - With a gap tolerance, bridges are chosen greedily: an end takes the nearest free end
//!   within `gap`, in order of x. An end outside the window can take a partner first and so
//!   change which ends stay free, a chain that can reach the boundary through ends of curves
//!   inside the window. So the free ends of the window's graph (`region::free_ends`, the ends
//!   the bridging works on) are grouped by distance, and a boundary is settled only when no
//!   group that comes near it has an end near the window's edge. Then every end that could
//!   take part in a bridge near the boundary was searched. A turned segment can also free
//!   the end of a curve that touched it, or catch one, so the snapping check above covers
//!   these groups' ends, grown by `reach`, as well as the boundary.
//!
//! Not covered:
//!
//! - The whole-space search's own work limits: `snap_ends` and gap bridging stop after a
//!   budget of comparisons, the crossing search after its pair budget, and `snap_ends` does
//!   nothing past 60,000 segments (counting empty ones). A window search stays under them, so
//!   in a large drawing the window can close a boundary the whole-space search leaves open.
//! - Rounding: an end of a curve outside the window can snap onto a searched curve away from
//!   the boundary, which splits that segment in the whole space only. Crossings on the pieces
//!   are computed from different points and can differ in the last bits.
//! - Vertex merging counts tolerance cells from the corner of the searched curves' bounds, so
//!   two vertices less than the vertex tolerance apart can merge in one search and not the
//!   other (the whole-space search changes the same way when any unrelated curve is added).

use std::collections::HashMap;

use cadcraft_doc::Handle;
use cadcraft_geom::{Bounds2, Vec2, region};

use super::arcs::Piece;
use crate::{EngineError, Result};

/// How many times the window around a pick point doubles before the whole space is searched.
const WINDOW_STEPS: u32 = 12;

/// How many times the first window may halve when its curves are over the search's cap.
const MAX_HALVINGS: u32 = 64;

/// Upper bound on the end pairs compared when grouping ends; past it the window grows.
const MAX_END_PAIRS: usize = 5_000_000;

/// Upper bound on the work for `snap_ends`' reach: an (end, curve outside the window) bounds
/// test per curve, plus one per point of the curves whose bounds pass; past it the window
/// grows.
const MAX_SNAP_CHECKS: usize = 20_000_000;

/// Every boundary candidate in a space: tessellated outlines, the object and exact piece behind
/// each, and the flattening tolerance.
pub(super) struct Outlines {
    pub polys: Vec<Vec<Vec2>>,
    pub owners: Vec<Handle>,
    pub pieces: Vec<Option<Piece>>,
    pub ftol: f64,
}

/// A boundary and the curves it was found among.
#[derive(Debug)]
pub(super) struct Found {
    pub boundary: region::Boundary,
    /// Index into [`Outlines::polys`] of each searched curve, in the order the boundary's
    /// `outer_edges`, `outer_sources` and island `sources` count them.
    pub used: Vec<usize>,
}

impl Found {
    /// The object behind each searched curve.
    pub(super) fn owners(&self, o: &Outlines) -> Vec<Handle> {
        self.used.iter().filter_map(|&i| o.owners.get(i).copied()).collect()
    }

    /// The exact piece behind each searched curve.
    pub(super) fn pieces(&self, o: &Outlines) -> Vec<Option<Piece>> {
        self.used.iter().map(|&i| o.pieces.get(i).copied().flatten()).collect()
    }
}

/// Window half-sizes for a space of size `size` (width + height of its extents): from
/// `size / 4096` up to `size / 2`.
pub(super) fn radii(size: f64) -> impl Iterator<Item = f64> {
    (0..WINDOW_STEPS).map(move |k| size / f64::from(1u32 << (WINDOW_STEPS - k)))
}

fn not_found() -> EngineError {
    EngineError::Other("Valid hatch boundary not found.".into())
}

/// The boundary around `p` (vertex tolerance `tol`, gaps up to `gap` closed), searched in
/// windows of half-size `radii` around it and then in the whole space.
pub(super) fn boundary_near(o: &Outlines, p: Vec2, tol: f64, gap: f64, radii: impl IntoIterator<Item = f64>) -> Result<Found> {
    if !p.is_finite() {
        return Err(not_found());
    }
    let bounds: Vec<Bounds2> = o.polys.iter().map(|pl| Bounds2::from_points(pl.iter().copied())).collect();
    let reach = gap.max(0.0) + 2.0 * o.ftol + 2.0 * tol;
    // The last window's search: its curves (indices into `o.polys`), as searched, and the
    // boundary found among them.
    let mut last: Option<(Vec<usize>, Vec<Vec<Vec2>>, Option<region::Boundary>)> = None;
    // Whether a window held any curve. A boundary around the point crosses the horizontal line
    // through it on both sides, within the space's width of each other, so with no curve
    // within half the space's size of the point there is none.
    let mut near_curves = false;
    let square = |r: f64| Bounds2::new(p - Vec2::new(r, r), p + Vec2::new(r, r));
    // The curves with a segment in the window: a long curve's bounds can hold the point while
    // the curve passes far from it.
    let curves_in = |w: &Bounds2| -> Vec<usize> {
        bounds.iter().zip(&o.polys).enumerate().filter(|(_, (b, pl))| b.intersects(w) && reaches_into(pl, w)).map(|(i, _)| i).collect()
    };
    let mut radii: Vec<f64> = radii.into_iter().filter(|r| r.is_finite() && *r > 0.0).collect();
    // One far curve makes the space, and so the first window, large. While that window's curves
    // are over the cap (so every larger one's are too), halve it. After MAX_HALVINGS it can
    // still be over the cap, and its search answers "Too many objects".
    if let Some(&first) = radii.first() {
        let mut r = first;
        let mut halvings = 0;
        while halvings < MAX_HALVINGS && raw_segments(o, &curves_in(&square(r)), tol) > region::MAX_SEGMENTS {
            r /= 2.0;
            halvings += 1;
        }
        if r < first {
            // The windows from that one down, small ones first, as for a space of its size.
            radii.splice(0..0, self::radii(2.0 * r));
        }
    }
    for r in radii {
        let w = square(r);
        let used = curves_in(&w);
        near_curves |= !used.is_empty();
        if used.len() == o.polys.len() {
            break;
        }
        // The curves only grow with the window: the same number is the same curves and the
        // same search, but the larger window can settle its boundary.
        if last.as_ref().is_none_or(|(u, ..)| u.len() != used.len()) {
            let polys = snapped(o, &used, tol);
            let b = region::boundary_at_gap(&polys, p, tol, gap);
            // Counted before snapping, which can add vertices here that the whole space doesn't.
            // Every larger window holds these curves too, and so does the whole space, whose
            // curves then have more than the cap's segments: `snap_ends` leaves them as drawn,
            // and its search refuses them too.
            if b.is_none() && raw_segments(o, &used, tol) > region::MAX_SEGMENTS {
                return Err(too_many());
            }
            last = Some((used, polys, b));
        }
        if let Some((used, polys, Some(b))) = &last
            && let Some(zone) = settled(b, polys, w, reach, tol, gap)
            && no_snap_from_outside(o, used, polys, zone, w, tol, || {
                bounds.iter().enumerate().filter(|(i, _)| used.binary_search(i).is_err()).map(|(i, b)| (*b, i)).collect()
            })
            && let Some((used, _, Some(b))) = last.take()
        {
            return Ok(Found { boundary: b, used });
        }
    }
    let all: Vec<usize> = (0..o.polys.len()).collect();
    let polys = snapped(o, &all, tol);
    match region::boundary_at_gap(&polys, p, tol, gap) {
        Some(b) => Ok(Found { boundary: b, used: all }),
        // The search refused the whole space; curves near the point may enclose it.
        None if near_curves && segments(&polys, tol) > region::MAX_SEGMENTS => Err(too_many()),
        None => Err(not_found()),
    }
}

fn too_many() -> EngineError {
    EngineError::Other("Too many objects around the point to find a hatch boundary. Select the boundary objects instead.".into())
}

/// The curves `used`, with ends that stop just short of a flattened curve moved onto it.
fn snapped(o: &Outlines, used: &[usize], tol: f64) -> Vec<Vec<Vec2>> {
    let polys: Vec<Vec<Vec2>> = used.iter().filter_map(|&i| o.polys.get(i).cloned()).collect();
    // A line that ends on a flattened curve (an ellipse) can stop short of its chords.
    region::snap_ends(&polys, o.ftol, tol)
}

/// The segments the boundary search counts against its cap (finite, longer than `tol`).
fn segments<'a>(polys: impl IntoIterator<Item = &'a Vec<Vec2>>, tol: f64) -> usize {
    let tol = tol.max(1e-12);
    polys.into_iter().flat_map(|pl| pl.windows(2)).filter(|w| matches!(w, [a, b] if a.is_finite() && b.is_finite() && !a.near(*b, tol))).count()
}

/// [`segments`] of the curves `used` as drawn, before snapping.
fn raw_segments(o: &Outlines, used: &[usize], tol: f64) -> usize {
    segments(used.iter().filter_map(|&i| o.polys.get(i)), tol)
}

/// True when a finite segment (or the single point) of `pl` lies in `w` at least in part.
fn reaches_into(pl: &[Vec2], w: &Bounds2) -> bool {
    if let [a] = pl {
        return a.is_finite() && w.contains(*a);
    }
    pl.windows(2).any(|s| match s {
        [a, b] if a.is_finite() && b.is_finite() => segment_meets(*a, *b, w),
        _ => false,
    })
}

/// True when the segment `a`-`b` meets the box `w`: its bounds meet the box, and the box's
/// corners are not all strictly on one side of its line.
fn segment_meets(a: Vec2, b: Vec2, w: &Bounds2) -> bool {
    if !Bounds2::new(a, b).intersects(w) {
        return false;
    }
    if w.contains(a) || w.contains(b) {
        return true;
    }
    let side = w.corners().map(|c| (b - a).cross(c - a));
    !(side.iter().all(|&x| x > 0.0) || side.iter().all(|&x| x < 0.0))
}

/// The area around the boundary `b` found among `polys` where snapping can change it, when
/// nothing outside the window `w` can change it otherwise (see the module comment): the
/// boundary's bounding box and, with a gap tolerance, the ends whose bridges can reach it,
/// grown by `reach`. `None` when something outside can.
fn settled(b: &region::Boundary, polys: &[Vec<Vec2>], w: Bounds2, reach: f64, tol: f64, gap: f64) -> Option<Bounds2> {
    // The islands lie inside the outer loop.
    let near = Bounds2::from_points(b.outer.iter().copied()).expand(reach);
    if !w.contains_box(&near) {
        return None;
    }
    // No bridges: as `region::build_gap` decides.
    if !(gap.is_finite() && gap > tol) {
        return Some(near);
    }
    // The ends `build_gap` bridges: vertices with one edge in the search's graph.
    let ends = region::free_ends(polys, tol)?;
    let chained = ends_stay_inside(&ends, near, w.expand(-reach), reach)?;
    Some(near.union(&chained.expand(reach)))
}

/// True when `snap_ends` moves the searched curves in `zone` (from [`settled`]) the same way in
/// the window `w` as in the whole space. It works from the curves as drawn (`used`; `polys` are
/// them as the window snapped them), one end at a time: an end goes to the nearest curve
/// within the flattening tolerance, and a vertex is inserted on that curve where it lands.
/// The whole space differs only through curves outside the window (`outside` gives their
/// bounds and indices into `o.polys`). For every end segment of a searched open curve that
/// comes near `zone`:
///
/// - no curve outside the window is within twice that reach of the end, so the end goes where
///   it goes in the window;
/// - if the end moves, no curve outside the window is within twice that reach of the segment.
///   An end that lands on the segment is within reach of it, so no end of a curve outside
///   lands there, and an end of a searched curve that does is too far from the curves outside
///   to go elsewhere: the same vertices are inserted on it and the same piece turns with the
///   moved end.
///
/// False also when the checks run out of budget.
fn no_snap_from_outside(
    o: &Outlines,
    used: &[usize],
    polys: &[Vec<Vec2>],
    zone: Bounds2,
    w: Bounds2,
    tol: f64,
    outside: impl Fn() -> Vec<(Bounds2, usize)>,
) -> bool {
    let slack = 2.0 * o.ftol + 2.0 * tol;
    let near = zone.expand(slack);
    let safe = w.expand(-slack);
    let mut far: Option<Vec<(Bounds2, usize)>> = None;
    let mut budget = MAX_SNAP_CHECKS;
    for (k, pl) in used.iter().filter_map(|&i| o.polys.get(i)).enumerate() {
        let (Some(&first), Some(&last)) = (pl.first(), pl.last()) else { continue };
        // `snap_ends` leaves closed curves alone.
        if pl.len() < 2 || first.near(last, tol) {
            continue;
        }
        let n = pl.len();
        let snapped = polys.get(k);
        let tips =
            [(first, pl.get(1), snapped.and_then(|s| s.first())), (last, n.checked_sub(2).and_then(|j| pl.get(j)), snapped.and_then(|s| s.last()))];
        for (e, next, moved_to) in tips {
            let Some(&next) = next else { continue };
            let seg = Bounds2::from_points([e, next]);
            if !e.is_finite() || !seg.intersects(&near) {
                continue;
            }
            let moved = moved_to.is_some_and(|q| *q != e);
            // An end inside `safe` is farther than `slack` from every curve outside the window.
            if safe.contains(e) && !moved {
                continue;
            }
            let curves = far.get_or_insert_with(&outside);
            let Some(left) = budget.checked_sub(curves.len()) else { return false };
            budget = left;
            let reach = if moved { seg.expand(slack) } else { Bounds2::from_points([e]).expand(slack) };
            for &(cb, i) in curves.iter() {
                if !cb.intersects(&reach) {
                    continue;
                }
                // Segment by segment: a long curve's bounds can cover the window.
                let Some(pl) = o.polys.get(i) else { continue };
                let Some(left) = budget.checked_sub(pl.len()) else { return false };
                budget = left;
                if reaches_into(pl, &reach) {
                    return false;
                }
            }
        }
    }
    true
}

/// When every group of ends (ends within `reach` of each other, chained) that has an end in
/// `near` lies inside `inner` (the window shrunk by `reach`), so no end outside the window is
/// within bridging distance of any of them: the bounds of those groups' ends. `None` when one
/// doesn't, or when grouping runs out of budget.
#[expect(
    clippy::cast_possible_truncation,
    reason = "Rounded cell coordinates intentionally use the saturating f64-to-i64 conversion; a saturated cell only costs comparisons."
)]
fn ends_stay_inside(ends: &[Vec2], near: Bounds2, inner: Bounds2, reach: f64) -> Option<Bounds2> {
    if !(reach.is_finite() && reach > 0.0) {
        return None;
    }
    let origin = near.min;
    let cell = |q: Vec2| (((q.x - origin.x) / reach).floor() as i64, ((q.y - origin.y) / reach).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, q) in ends.iter().enumerate() {
        grid.entry(cell(*q)).or_default().push(i);
    }
    let mut parent: Vec<usize> = (0..ends.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while let Some(&up) = parent.get(i) {
            if up == i {
                break;
            }
            let grand = parent.get(up).copied().unwrap_or(up);
            if let Some(slot) = parent.get_mut(i) {
                *slot = grand;
            }
            i = up;
        }
        i
    }
    let mut budget = MAX_END_PAIRS;
    for (i, q) in ends.iter().enumerate() {
        let (cx, cy) = cell(*q);
        for dx in -1..=1 {
            for dy in -1..=1 {
                let Some(list) = grid.get(&(cx.saturating_add(dx), cy.saturating_add(dy))) else { continue };
                for &j in list {
                    if j <= i {
                        continue;
                    }
                    let left = budget.checked_sub(1)?;
                    budget = left;
                    if ends.get(j).is_some_and(|e| e.dist(*q) <= reach) {
                        let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
                        if let Some(slot) = parent.get_mut(ri) {
                            *slot = rj;
                        }
                    }
                }
            }
        }
    }
    let mut touching = std::collections::HashSet::new();
    for (i, q) in ends.iter().enumerate() {
        if near.contains(*q) {
            touching.insert(root(&mut parent, i));
        }
    }
    let mut chained = Bounds2::EMPTY;
    for (i, q) in ends.iter().enumerate() {
        if touching.contains(&root(&mut parent, i)) {
            if !inner.contains(*q) {
                return None;
            }
            chained.add(*q);
        }
    }
    Some(chained)
}

#[cfg(test)]
mod tests {
    use cadcraft_doc::{Common, EntityKind, Line, Space};
    use cadcraft_geom::Vec3;
    use serde_json::json;

    use super::*;
    use crate::Session;

    /// Outlines of loose polylines, each its own object (handle = index + 1).
    fn loose(polys: Vec<Vec<Vec2>>, ftol: f64) -> Outlines {
        let n = polys.len();
        Outlines { polys, owners: (1..=n as u64).map(Handle).collect(), pieces: vec![None; n], ftol }
    }

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// A boundary in terms of the original curves: outer loop, the curve of each edge, islands.
    type Normal = (Vec<Vec2>, Vec<Option<usize>>, Vec<(Vec<Vec2>, Vec<usize>)>);

    fn normal(f: &Found) -> Normal {
        let orig = |k: &usize| f.used.get(*k).copied().unwrap();
        let b = &f.boundary;
        (
            b.outer.clone(),
            b.outer_edges.iter().map(|e| e.as_ref().map(orig)).collect(),
            b.islands.iter().map(|i| (i.outline.clone(), i.sources.iter().map(orig).collect())).collect(),
        )
    }

    /// The window search and the whole-space search agree: same boundary from the same curves,
    /// or both fail with the same message. Returns how many curves the window search used.
    fn agree(o: &Outlines, p: Vec2, tol: f64, gap: f64, radii: impl IntoIterator<Item = f64>) -> Option<usize> {
        let win = boundary_near(o, p, tol, gap, radii);
        let full = boundary_near(o, p, tol, gap, []);
        match (win, full) {
            (Ok(a), Ok(b)) => {
                assert_eq!(normal(&a), normal(&b), "window and whole-space boundaries differ at {p:?}");
                Some(a.used.len())
            }
            (Err(a), Err(b)) => {
                assert_eq!(a.to_string(), b.to_string());
                None
            }
            (a, b) => panic!("window {:?} vs whole space {:?} at {p:?}", a.map(|f| normal(&f)), b.map(|f| normal(&f))),
        }
    }

    #[test]
    fn a_bridge_chain_from_outside_the_window_is_not_settled() {
        // A square whose right side has a 0.8 gap between u = (10, 9) and v = (10, 9.8), with
        // HPGAPTOL 1. Free ends outside it, in x order: w (outside the window), x, y.
        // Whole space: w takes x, so y takes v and u is left open: no boundary.
        // Window without w: x takes y, u takes v and the square closes, well inside the window.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 9.0)],  // ends at u
            vec![v(10.0, 10.0), v(10.0, 9.8)], // ends at v
            vec![v(9.7, 10.6), v(11.5, 10.6)], // y = (9.7, 10.6)
            vec![v(8.0, 11.4), v(9.2, 11.4)],  // x = (9.2, 11.4)
            vec![v(8.9, 12.3), v(8.9, 13.5)],  // w = (8.9, 12.3), outside the window
        ];
        let o = loose(polys, 1e-4);
        let p = v(5.0, 5.0);
        // The window (-2, -2)..(12, 12) holds every curve but w's and the square with a margin.
        assert!(boundary_near(&o, p, 1e-9, 1.0, []).is_err(), "the whole-space search finds no boundary");
        assert_eq!(agree(&o, p, 1e-9, 1.0, [7.0]), None);
        // Without the gap tolerance nothing is bridged and both fail too.
        assert_eq!(agree(&o, p, 1e-9, 0.0, [7.0]), None);
    }

    #[test]
    fn a_bridged_gap_well_inside_the_window_settles() {
        // A square with a 0.8 gap in its right side and HPGAPTOL 1: the only free ends are the
        // gap's, far from the window's edge, so the window's bridged square stands, and it is
        // the whole-space answer. The line far away is never searched.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 4.6)],
            vec![v(10.0, 10.0), v(10.0, 5.4)],
            vec![v(60.0, 60.0), v(61.0, 60.0)],
        ];
        let o = loose(polys, 1e-4);
        let used = agree(&o, v(5.0, 5.0), 1e-9, 1.0, [20.0]).expect("the bridged square is found");
        assert_eq!(used, 5, "the far line stays outside the window");
    }

    #[test]
    fn a_boundary_crossing_the_first_windows_is_found_by_a_larger_one() {
        // A long room of four separate lines; the pick is near its left end. The first windows
        // miss the right side, so the open room leaks into the enclosing circle, whose outline
        // is larger than those windows: not settled, the window grows until the right side is
        // in. The line far away is never searched, so the room comes from a window.
        let mut polys = vec![
            vec![v(0.0, 0.0), v(100.0, 0.0)],
            vec![v(100.0, 0.0), v(100.0, 4.0)],
            vec![v(100.0, 4.0), v(0.0, 4.0)],
            vec![v(0.0, 4.0), v(0.0, 0.0)],
        ];
        let circle: Vec<Vec2> = (0..=64).map(|k| v(50.0, 2.0) + Vec2::from_angle(f64::from(k) * std::f64::consts::TAU / 64.0) * 80.0).collect();
        polys.push(circle);
        polys.push(vec![v(1000.0, 1000.0), v(1001.0, 1000.0)]);
        let o = loose(polys, 1e-3);
        let p = v(2.0, 2.0);
        let windows = [1.0, 4.0, 16.0, 64.0, 128.0];
        // Each window up to 64 finds the circle (or nothing) and doesn't stop there.
        for r in [1.0, 4.0, 16.0, 64.0] {
            let w = Bounds2::new(p - Vec2::new(r, r), p + Vec2::new(r, r));
            let polys: Vec<Vec<Vec2>> = o.polys.iter().filter(|pl| Bounds2::from_points(pl.iter().copied()).intersects(&w)).cloned().collect();
            if let Some(b) = region::boundary_at_gap(&polys, p, 1e-9, 0.0) {
                assert!(settled(&b, &polys, w, 2e-3, 1e-9, 0.0).is_none(), "window {r} settled on {:?}", b.outer_sources);
            }
        }
        let f = boundary_near(&o, p, 1e-9, 0.0, windows).unwrap();
        assert_eq!(f.used.len(), 5, "found in the window of 128, not the whole space");
        let mut sources: Vec<usize> = f.boundary.outer_sources.iter().map(|k| f.used[*k]).collect();
        sources.sort_unstable();
        assert_eq!(sources, vec![0, 1, 2, 3], "the room, not the circle");
        agree(&o, p, 1e-9, 0.0, windows);
    }

    #[test]
    fn a_boundary_settles_in_a_larger_window_with_the_same_curves() {
        // The room's outline reaches into the smallest window, so it is found there but not
        // settled. The next window holds the same curves and settles it. A search that skipped
        // it would go on to the one after, which holds the crowd, over the search's cap.
        let mut polys = vec![vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0), v(0.0, 0.0)]];
        for i in 0..70_000u32 {
            let (x, y) = (100.0 + f64::from(i % 500) * 3.0, f64::from(i / 500) * 3.0);
            polys.push(vec![v(x, y), v(x + 1.0, y + 1.0)]);
        }
        let o = loose(polys, 1e-3);
        // The smallest window's edges touch the room's sides.
        let f = boundary_near(&o, v(5.0, 5.0), 1e-9, 0.0, [5.0, 8.0, 1000.0]).unwrap();
        assert_eq!(f.used, vec![0]);
    }

    #[test]
    fn a_line_end_just_short_of_the_boundary_keeps_the_window_growing() {
        // A line outside the window ends 0.3 short of the square, within the flattening
        // tolerance (0.5): the whole-space search pulls its end onto the square's side, which
        // gains a vertex there. The window that holds the square but not the line, by less than
        // twice that tolerance, must not settle.
        let polys = vec![vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0), v(0.0, 0.0)], vec![v(10.3, 5.0), v(20.0, 5.0)]];
        let o = loose(polys, 0.5);
        let p = v(5.0, 5.0);
        let full = boundary_near(&o, p, 1e-9, 0.0, []).unwrap();
        assert!(full.boundary.outer.iter().any(|q| q.near(v(10.0, 5.0), 1e-9)), "the line's end is snapped onto the side");
        agree(&o, p, 1e-9, 0.0, [5.2, 50.0]);
    }

    #[test]
    fn a_bridge_chain_through_a_spike_is_not_settled() {
        // As a_bridge_chain_from_outside_the_window_is_not_settled, with x the tip of a spike
        // (8, 11.4) -> (9.2, 11.4) -> (8, 11.4): its two neighbours are one vertex, so the tip is
        // a free end as much as a line's end is.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 9.0)],
            vec![v(10.0, 10.0), v(10.0, 9.8)],
            vec![v(9.7, 10.6), v(11.5, 10.6)],
            vec![v(8.0, 11.4), v(9.2, 11.4), v(8.0, 11.4)],
            vec![v(8.9, 12.3), v(8.9, 13.5)],
        ];
        let o = loose(polys, 1e-4);
        let p = v(5.0, 5.0);
        assert!(boundary_near(&o, p, 1e-9, 1.0, []).is_err(), "the whole-space search finds no boundary");
        assert_eq!(agree(&o, p, 1e-9, 1.0, [7.0]), None);
    }

    #[test]
    fn a_bridge_chain_through_an_end_beside_a_dropped_segment_is_not_settled() {
        // The same chain, with x = (9.2, 11.4) followed by a point that isn't finite: the search
        // drops that segment, so x is a free end in the middle of its curve.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 9.0)],
            vec![v(10.0, 10.0), v(10.0, 9.8)],
            vec![v(9.7, 10.6), v(11.5, 10.6)],
            vec![v(8.0, 11.4), v(9.2, 11.4), v(f64::NAN, f64::NAN), v(8.0, 11.4)],
            vec![v(8.9, 12.3), v(8.9, 13.5)],
        ];
        let o = loose(polys, 1e-4);
        let p = v(5.0, 5.0);
        assert!(boundary_near(&o, p, 1e-9, 1.0, []).is_err(), "the whole-space search finds no boundary");
        assert_eq!(agree(&o, p, 1e-9, 1.0, [7.0]), None);
    }

    #[test]
    fn a_line_end_near_a_curve_outside_the_window_is_not_settled() {
        // A line from inside the room ends 0.005 short of a long line outside the window, within
        // the flattening tolerance (0.01): the whole-space search pulls its end onto that line,
        // which tilts it and moves where it crosses the room's side.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0), v(0.0, 0.0)],
            vec![v(5.0, 2.0), v(30.0, 7.0)],
            vec![v(30.005, -50.0), v(30.005, 50.0)],
        ];
        let o = loose(polys, 0.01);
        let p = v(2.0, 8.0);
        let full = boundary_near(&o, p, 1e-9, 0.0, []).unwrap();
        assert!(!full.boundary.outer.iter().any(|q| q.near(v(10.0, 3.0), 1e-6)), "the snapped line crosses the side elsewhere");
        agree(&o, p, 1e-9, 0.0, [19.0, 1000.0]);
    }

    #[test]
    fn a_bridge_chain_through_a_pinched_tip_is_not_settled() {
        // The same chain, with x the tip of a narrow V whose arms a closed rectangle crosses
        // next to the tip. The crossings are under the vertex tolerance apart and here fall in
        // one vertex (merging goes by cells, so the first assertion checks it), which leaves
        // the tip one edge: a free end although its neighbours along the V are far apart.
        let left = 9.2 - 1e-8;
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 9.0)],
            vec![v(10.0, 10.0), v(10.0, 9.8)],
            vec![v(9.7, 10.6), v(11.5, 10.6)],
            vec![v(8.0, 11.45), v(9.2, 11.4), v(8.0, 11.35)],
            vec![v(8.9, 12.3), v(8.9, 13.5)],
            vec![v(10.5, 11.5), v(left, 11.5), v(left, 11.3), v(10.5, 11.3), v(10.5, 11.5)],
        ];
        let o = loose(polys, 1e-4);
        assert!(region::free_ends(&o.polys, 1e-9).unwrap_or_default().contains(&v(9.2, 11.4)), "the tip is a free end");
        let p = v(5.0, 5.0);
        assert!(boundary_near(&o, p, 1e-9, 1.0, []).is_err(), "the whole-space search finds no boundary");
        assert_eq!(agree(&o, p, 1e-9, 1.0, [7.0]), None);
    }

    #[test]
    fn a_line_end_pinned_by_a_curve_outside_the_window_is_not_settled() {
        // A line from inside the room whose far end snaps onto a searched curve in both
        // searches. A line outside the window ends 0.006 from it, so the whole-space search
        // also inserts a vertex there, and only the piece past that vertex turns with the moved
        // end: the line crosses the room's side elsewhere than in the window.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0), v(0.0, 0.0)],
            vec![v(5.0, 2.0), v(40.0, 9.0)],
            vec![v(20.0, 20.0), v(40.005, 20.0), v(40.005, 0.0)],
            vec![v(25.0, 6.006), v(25.0, 50.0)],
        ];
        let o = loose(polys, 0.01);
        agree(&o, v(2.0, 8.0), 1e-9, 0.0, [19.0, 1000.0]);
    }

    #[test]
    fn a_vertex_snapped_on_in_the_window_only_is_not_settled() {
        // A line from inside the room ends 0.005 from a curve outside the window. Another
        // searched line ends 0.006 from the first, on that outside curve: in the window it snaps
        // onto the first line and splits it, which hides the first line's end segment from the
        // boundary; in the whole space it touches the outside curve and stays.
        let f = v(29.5, 6.90612);
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0), v(0.0, 0.0)],
            vec![v(5.0, 2.0), v(30.0, 7.0)],
            vec![v(15.0, 20.0), f],
            vec![v(30.005, 6.0), v(30.005, 8.0), f],
        ];
        let o = loose(polys, 0.01);
        agree(&o, v(2.0, 8.0), 1e-9, 0.0, [19.0, 1000.0]);
    }

    #[test]
    fn a_line_end_snapped_inside_the_window_is_checked_along_its_segment() {
        // A line from outside the window crosses the room and ends 0.005 short of its right
        // side, so both searches pull the end onto the side. A line outside the window ends
        // 0.006 from the first one, far from the room: the whole-space search inserts a vertex
        // there, and only the piece past it turns with the moved end.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0), v(0.0, 0.0)],
            vec![v(-30.0, -4.0), v(9.995, 4.0)],
            vec![v(-25.0, -2.99385), v(-25.0, 50.0)],
        ];
        let o = loose(polys, 0.01);
        agree(&o, v(2.0, 8.0), 1e-9, 0.0, [19.0, 1000.0]);
    }

    /// The room (0, 0)-(10, 10), and `n` lines that don't touch it.
    fn room_and(lines: impl IntoIterator<Item = Vec<Vec2>>) -> Vec<Vec<Vec2>> {
        let mut polys = vec![vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0), v(0.0, 0.0)]];
        polys.extend(lines);
        polys
    }

    #[test]
    fn one_far_curve_does_not_make_the_first_window_take_in_a_crowd() {
        // A crowd over the search's cap 100 units from the room, and one line ten million units
        // away: the space's size makes the first window thousands of units wide. Smaller
        // windows are tried until one is under the cap.
        let crowd = (0..70_000u32).map(|i| {
            let (x, y) = (100.0 + f64::from(i % 500) * 3.0, f64::from(i / 500) * 3.0);
            vec![v(x, y), v(x + 1.0, y + 1.0)]
        });
        let mut polys = room_and(crowd);
        polys.push(vec![v(1.0e7, 1.0e7), v(1.0e7 + 1.0, 1.0e7 + 1.0)]);
        let o = loose(polys, 1e-3);
        let size = 2.0e7;
        assert!(radii(size).next().is_some_and(|r| r > 1000.0), "the first window holds the crowd");
        let f = boundary_near(&o, v(5.0, 5.0), 1e-9, 0.0, radii(size)).unwrap();
        assert_eq!(f.used, vec![0]);
    }

    #[test]
    fn long_lines_whose_bounds_hold_the_point_are_not_searched() {
        // Over the search's cap, long diagonal lines pass 600 units from the room, but each one's
        // bounds hold the point.
        let far = (0..70_000u32).map(|i| {
            let d = f64::from(i) * 0.01;
            vec![v(100.0 + d, -1000.0), v(-1000.0, 100.0 + d)]
        });
        let o = loose(room_and(far), 1e-4);
        let f = boundary_near(&o, v(5.0, 5.0), 1e-9, 0.0, [1.0, 8.0, 1000.0]).unwrap();
        assert_eq!(f.used, vec![0]);
    }

    #[test]
    fn a_line_end_under_a_long_line_s_bounds_still_settles() {
        // As long_lines_whose_bounds_hold_the_point_are_not_searched, with a line across the
        // room that runs out of the window: its far end lies inside the long lines' bounds but
        // far from every one of them, so nothing outside can pull it.
        let far = (0..70_000u32).map(|i| {
            let d = f64::from(i) * 0.01;
            vec![v(100.0 + d, -1000.0), v(-1000.0, 100.0 + d)]
        });
        let mut polys = room_and([vec![v(0.0, 5.0), v(30.0, 5.0)]]);
        polys.extend(far);
        let o = loose(polys, 1e-4);
        let f = boundary_near(&o, v(5.0, 2.0), 1e-9, 0.0, [8.0, 1000.0]).unwrap();
        assert_eq!(f.used, vec![0, 1]);
    }

    #[test]
    fn a_window_over_the_cap_only_after_snapping_keeps_growing() {
        // The window holds 59,999 segments. Two lines in it end 0.006 from a line in the window
        // and 0.005 from the ends of a line outside it: the window snaps them onto the first,
        // which gains two vertices and goes over the cap, while the whole space snaps them onto
        // the second's ends, adds none, and stays at the cap.
        let rows = (0..1000u32).map(|k| {
            let y = -14.0 + f64::from(k) * 0.038;
            let n = if k < 999 { 60 } else { 52 };
            (0..=n).map(|j| v(-14.0 + f64::from(j) * 13.0 / f64::from(n), y)).collect::<Vec<_>>()
        });
        // The snapping lines come first: `snap_ends` stops after a budget of comparisons.
        let mut polys = room_and([vec![v(24.993, 0.0), v(24.993, 10.0)], vec![v(20.0, 3.0), v(24.999, 3.0)], vec![v(20.0, 7.0), v(24.999, 7.0)]]);
        polys.extend(rows);
        polys.push(vec![v(25.004, 3.0), v(25.004, 7.0)]);
        let o = loose(polys, 0.01);
        let n = o.polys.len();
        let all: Vec<usize> = (0..n).collect();
        let inside: Vec<usize> = (0..n - 1).collect();
        assert_eq!(segments(&snapped(&o, &all, 1e-9), 1e-9), region::MAX_SEGMENTS);
        assert_eq!(segments(&snapped(&o, &inside, 1e-9), 1e-9), region::MAX_SEGMENTS + 1);
        assert!(agree(&o, v(5.0, 5.0), 1e-9, 0.0, [20.0]).is_some(), "the whole space finds the room");
    }

    #[test]
    fn a_window_over_the_cap_before_snapping_is_refused_in_the_whole_space_too() {
        // The window holds 60,001 segments as drawn. One line's last segment is 0.005 long and
        // its end lies 0.005 from the end of another line, where snapping alone would move it
        // and empty that segment (one fewer). The early "Too many objects" relies on
        // `snap_ends` leaving curves over the cap as drawn, in the window and in the whole
        // space, so that both searches refuse them.
        let rows = (0..1000u32).map(|k| {
            let y = -14.0 + f64::from(k) * 0.038;
            let n = if k < 999 { 60 } else { 52 };
            (0..=n).map(|j| v(-14.0 + f64::from(j) * 13.0 / f64::from(n), y)).collect::<Vec<_>>()
        });
        let short = vec![vec![v(20.0, 3.0), v(22.0, 3.0), v(22.005, 3.0)], vec![v(22.0, 3.0), v(22.0, 6.0)]];
        assert!(segments(&region::snap_ends(&short, 0.01, 1e-9), 1e-9) < segments(&short, 1e-9));
        let mut polys = room_and(short);
        polys.extend([vec![v(20.0, 7.0), v(24.0, 7.0)], vec![v(20.0, 8.0), v(24.0, 8.0)]]);
        polys.extend(rows);
        polys.push(vec![v(500.0, 500.0), v(501.0, 500.0)]);
        let o = loose(polys, 0.01);
        let inside: Vec<usize> = (0..o.polys.len() - 1).collect();
        assert!(raw_segments(&o, &inside, 1e-9) > region::MAX_SEGMENTS);
        assert_eq!(segments(&snapped(&o, &inside, 1e-9), 1e-9), raw_segments(&o, &inside, 1e-9), "left as drawn");
        // The whole space's search refuses its curves.
        let all: Vec<usize> = (0..o.polys.len()).collect();
        assert_eq!(region::boundary_at_gap(&snapped(&o, &all, 1e-9), v(5.0, 5.0), 1e-9, 0.0).map(|b| b.outer), None);
        // The first window holds no curve, so it isn't halved; the second is over the cap.
        let e = boundary_near(&o, v(5.0, 5.0), 1e-9, 0.0, [1.0, 20.0, 1000.0]).err().map(|e| e.to_string());
        assert!(e.is_some_and(|e| e.starts_with("Too many objects")));
    }

    #[test]
    fn a_line_snapped_from_outside_the_window_frees_an_end_near_the_boundary() {
        // The square's right side has a gap (HPGAPTOL 1). A line from above ends on a long line
        // at y = 10.5, whose far end is 0.005 short of a line outside the window. In the whole
        // space that end is pulled up, the long line passes just above the other's end, and that
        // end, now free, takes the gap's upper end first: the square stays open.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 9.0)],
            vec![v(10.0, 10.0), v(10.0, 9.8)],
            vec![v(0.0, 10.5), v(30.0, 10.5)],
            vec![v(9.8, 15.0), v(9.8, 10.5)],
            vec![v(30.0, 10.505), v(40.0, 10.505)],
        ];
        let o = loose(polys, 0.01);
        let p = v(5.0, 5.0);
        assert!(boundary_near(&o, p, 1e-9, 1.0, []).is_err(), "the whole-space search finds no boundary");
        assert_eq!(agree(&o, p, 1e-9, 1.0, [20.0, 1000.0]), None);
    }

    #[test]
    fn a_line_snapped_from_outside_the_window_frees_an_end_in_a_bridge_chain() {
        // As a_bridge_chain_from_outside_the_window_is_not_settled, with the end that takes x
        // first made free by snapping: a line from above ends on a long line at y = 12.3, whose
        // far end is 0.005 short of a line outside the window. That end is farther than the gap
        // from the square, but within it of the chain of ends that reaches the square.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 9.0)],
            vec![v(10.0, 10.0), v(10.0, 9.8)],
            vec![v(9.7, 10.6), v(11.5, 10.6)],
            vec![v(8.0, 11.4), v(9.2, 11.4)],
            vec![v(0.0, 12.3), v(30.0, 12.3)],
            vec![v(9.0, 15.0), v(9.0, 12.3)],
            vec![v(30.0, 12.305), v(40.0, 12.305)],
        ];
        let o = loose(polys, 0.01);
        let p = v(5.0, 5.0);
        assert!(boundary_near(&o, p, 1e-9, 1.0, []).is_err(), "the whole-space search finds no boundary");
        assert_eq!(agree(&o, p, 1e-9, 1.0, [20.0, 1000.0]), None);
    }

    #[test]
    fn hostile_points_and_windows() {
        let o = loose(vec![vec![v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0), v(0.0, 0.0)]], 1e-4);
        for p in [v(f64::NAN, 0.5), v(f64::INFINITY, 0.5)] {
            assert_eq!(boundary_near(&o, p, 1e-9, 0.0, radii(2.0)).unwrap_err().to_string(), "Valid hatch boundary not found.");
        }
        // Windows of no size or not finite are skipped, without a panic.
        let f = boundary_near(&o, v(0.5, 0.5), 1e-9, 0.0, [0.0, -1.0, f64::NAN, f64::INFINITY, f64::MAX]).unwrap();
        assert_eq!(f.used, vec![0]);
        // An empty space, and a curve with a non-finite point.
        let empty = loose(Vec::new(), 1e-4);
        assert!(boundary_near(&empty, v(0.0, 0.0), 1e-9, 0.0, radii(1.0)).is_err());
        let nan = loose(vec![vec![v(f64::NAN, 0.0), v(f64::NAN, 1.0)]], 1e-4);
        assert!(boundary_near(&nan, v(0.0, 0.0), 1e-9, 1.0, radii(1.0)).is_err());
        // Each window doubles the last, up to half the space's size.
        let r: Vec<f64> = radii(100.0).collect();
        assert!(r.windows(2).all(|w| (w[1] - 2.0 * w[0]).abs() <= 1e-12 * w[1]) && r.last().is_some_and(|l| *l <= 50.0), "{r:?}");
    }

    /// `n` short diagonal lines in a grid 3 apart from `at`, added straight to the drawing.
    fn crowd(s: &mut Session, at: Vec2, n: u32) {
        let d = s.doc_mut().unwrap();
        for i in 0..n {
            let (x, y) = (at.x + f64::from(i % 500) * 3.0, at.y + f64::from(i / 500) * 3.0);
            let line = Line { a: Vec3::new(x, y, 0.0), b: Vec3::new(x + 1.0, y + 1.0, 0.0) };
            d.add(&Space::Model, Common::default(), EntityKind::Line(line)).unwrap();
        }
    }

    /// The space's outlines and the tolerances `loops_at` uses.
    fn space_outlines(s: &Session) -> (Outlines, f64, f64) {
        let d = s.doc().unwrap();
        let ext = d.extents(&Space::Model);
        let tol = ((ext.width() + ext.height()) * 1e-9).max(1e-9);
        (super::super::outlines(d, &Space::Model), tol, ext.width() + ext.height())
    }

    #[test]
    fn far_from_the_origin_the_window_answer_is_the_whole_space_answer() {
        // A drawing the whole-space search still takes (20,000 lines), a million units from the
        // origin, with boundaries of every kind among the crowd.
        let mut s = Session::new();
        let at = v(1.0e6, 1.0e6);
        crowd(&mut s, at, 20_000);
        let c = |x: f64, y: f64| json!([at.x + x, at.y + y]);
        // A rectangle with an island, beside the crowd.
        s.execute("rectang", &json!({ "p1": c(-60.0, -60.0), "p2": c(-20.0, -20.0) })).unwrap();
        s.execute("circle", &json!({ "center": c(-40.0, -40.0), "radius": 5 })).unwrap();
        // A square of four separate lines around part of the crowd and the rectangle.
        for (a, b) in [
            ((-100.0, -100.0), (400.0, -100.0)),
            ((400.0, -100.0), (400.0, 400.0)),
            ((400.0, 400.0), (-100.0, 400.0)),
            ((-100.0, 400.0), (-100.0, -100.0)),
        ] {
            s.execute("line", &json!({ "points": [c(a.0, a.1), c(b.0, b.1)] })).unwrap();
        }
        // A square with a 0.5 gap in one side, for HPGAPTOL.
        for pts in [
            vec![c(-90.0, 380.0), c(-90.0, 390.0), c(-80.0, 390.0)],
            vec![c(-80.0, 390.0), c(-80.0, 384.75)],
            vec![c(-80.0, 384.25), c(-80.0, 380.0), c(-90.0, 380.0)],
        ] {
            s.execute("pline", &json!({ "points": pts })).unwrap();
        }
        let (o, tol, size) = space_outlines(&s);
        let total = o.polys.len();
        let picks = [
            (-50.0, -50.0, 0.0), // the rectangle around the circle
            (-40.0, -40.0, 0.0), // inside the circle
            (-80.0, 200.0, 0.0), // the big square, outside the crowd
            (-85.0, 385.0, 0.0), // the gapped square, no gap tolerance: leaks into the big square
            (-85.0, 385.0, 1.0), // the gapped square, bridged
            (1.5, 0.2, 0.0),     // between two crowd lines: the big square with them inside
            (-500.0, 0.0, 0.0),  // outside everything
        ];
        let mut small = 0;
        for (x, y, gap) in picks {
            if let Some(used) = agree(&o, at + v(x, y), tol, gap, radii(size))
                && used * 10 < total
            {
                small += 1;
            }
        }
        assert!(small >= 3, "small boundaries are found among a small part of the drawing ({small})");
    }

    #[test]
    fn an_infinite_line_in_a_block_is_searched_in_every_window() {
        // A block's XLINE has no extents, so the insert's bounds sit around its other line,
        // far away; its outline (a long line through the room) cuts the room in two.
        let mut s = Session::new();
        s.execute("xline", &json!({ "base": [0, 0], "through": [1, 0] })).unwrap();
        s.execute("line", &json!({ "points": [[1000, 1000], [1001, 1001]] })).unwrap();
        let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
        assert_eq!(hs.len(), 2);
        s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": hs, "keep": "delete" })).unwrap();
        s.execute("insert", &json!({ "name": "B", "at": [0, 0] })).unwrap();
        s.execute("rectang", &json!({ "p1": [-10, -10], "p2": [10, 10] })).unwrap();
        let (o, tol, size) = space_outlines(&s);
        agree(&o, v(0.0, 5.0), tol, 0.0, radii(size)).expect("a boundary");
        let f = boundary_near(&o, v(0.0, 5.0), tol, 0.0, radii(size)).unwrap();
        let b = Bounds2::from_points(f.boundary.outer.iter().copied());
        assert!(b.min.y > -1.0, "the XLINE cuts the room: {b:?}");
        // A window found it, not the whole space: the block's other line was not searched.
        assert!(f.used.len() < o.polys.len(), "searched {} of {} curves", f.used.len(), o.polys.len());
    }

    #[test]
    fn a_crowded_drawing_searches_only_the_neighbourhood() {
        // Over the search's cap (70,000 lines), far from the origin: the whole-space search
        // gives up, the window search finds the room among a few curves.
        let mut s = Session::new();
        let at = v(5.0e5, -3.0e5);
        crowd(&mut s, at, 70_000);
        let c = |x: f64, y: f64| json!([at.x + x, at.y + y]);
        s.execute("rectang", &json!({ "p1": c(-30.0, -30.0), "p2": c(-10.0, -10.0) })).unwrap();
        let (o, tol, size) = space_outlines(&s);
        assert!(boundary_near(&o, at + v(-20.0, -20.0), tol, 0.0, []).is_err(), "the whole space is over the cap");
        let f = boundary_near(&o, at + v(-20.0, -20.0), tol, 0.0, radii(size)).unwrap();
        assert!(f.used.len() < 100, "searched {} of {} curves", f.used.len(), o.polys.len());
        assert_eq!(f.boundary.outer.len(), 4);
        // Inside the crowd no window closes a boundary and the whole space is over the cap.
        let e = boundary_near(&o, at + v(700.2, 200.9), tol, 0.0, radii(size)).unwrap_err().to_string();
        assert!(e.starts_with("Too many objects around the point"), "{e}");
        // Far from every curve the windows stay empty and the whole space is tried: as before.
        let e = boundary_near(&o, at + v(-9000.0, 0.0), tol, 0.0, radii(size)).unwrap_err().to_string();
        assert_eq!(e, "Valid hatch boundary not found.");
    }
}
