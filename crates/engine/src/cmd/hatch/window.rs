//! The boundary around a pick point in a large drawing (#1014).
//!
//! The boundary search (`region::boundary_at_gap`) refuses more than
//! [`region::MAX_SEGMENTS`] segments, so feeding it every curve of a large drawing found no
//! boundary anywhere. Here it gets only the curves with a segment in a square window around
//! the point, and the window doubles until the boundary found is *settled*: nothing outside the
//! window can change it. The last try is the whole space, the search as it was. The first
//! window is a fraction of the space's size; when one far curve makes that window take in more
//! than the cap, it is halved until it doesn't, and smaller windows go first. When a window
//! finds a boundary that isn't settled in it and the next one is over the cap, a few sizes
//! between are tried before answering "Too many objects": the smallest window that holds that
//! boundary, then sizes halfway to the smallest one over the cap ([`MAX_BETWEEN`]).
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
//! - An island is a group of curves not joined to the outer loop, and a curve outside the
//!   window can join a group anywhere along it: with a gap tolerance a group's curve can
//!   leave the loop through a bridge, which it crosses without a vertex. So a boundary is
//!   settled only when every curve of each island lies farther than `reach` inside the window.
//! - That planar argument needs every crossing to be a vertex, and a bridge (with a gap
//!   tolerance) crosses curves without one. A group of curves that leaves the outer loop
//!   through one of its bridges can be joined outside the window to curves that change the
//!   face traced around the point, directly or through a bridge or a snap to an end of it. The
//!   same goes for a bridge between other curves that crosses the loop or an island: a face
//!   traced through it leaves them. A bridge's end has one edge, so any curve but that edge's
//!   that meets a bridge crosses it. For every crossing of a bridge that comes near the
//!   boundary, by a segment or another bridge, the groups on both sides (but the outer loop's
//!   own group on its own bridges) must lie farther than `reach` inside the window, and the end
//!   and snapping checks below cover them as they cover the boundary.
//! - `snap_ends` also pulls an open end of a searched curve onto the nearest curve within the
//!   flattening tolerance, which may be outside the window, and that turns the end's segment.
//!   Where an end lands, it inserts a vertex, and only the piece past the last vertex inserted
//!   on an end segment turns with the end. So a boundary is settled only when, for every end
//!   segment of a searched curve near it (or, with a gap tolerance, near the ends whose bridges
//!   can reach it, below), no curve outside the window is within twice the flattening
//!   tolerance plus twice the vertex tolerance of the end, and, when the end moves, of the
//!   segment. Then the end goes to the same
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
//!   budget of comparisons, the crossing search after its pair budget, `snap_ends` does
//!   nothing past 60,000 segments (counting empty ones), and gap bridging takes only the first
//!   50,000 free ends of its graph (`region::free_ends` has no such cap). A window search has
//!   the same limits over its own curves and reaches them less often, so in a large drawing
//!   the two answers can differ.
//! - Rounding: an end of a curve outside the window can snap onto a searched curve away from
//!   the boundary, which splits that segment in the whole space only. Crossings on the pieces
//!   are computed from different points and can differ in the last bits.
//! - Vertex merging counts tolerance cells from the corner of the searched curves' bounds, so
//!   two vertices less than the vertex tolerance apart can merge in one search and not the
//!   other (the whole-space search changes the same way when any unrelated curve is added).
//! - Other limits both searches share, reached sooner or later depending on what was searched:
//!   the face trace's step limit (twice the vertex count), the first 64 ray hits tried, the
//!   islands' edge allowance, and two nearly parallel segments (cross product under 1e-14 of
//!   their lengths), which cross without a vertex.

use std::collections::{HashMap, HashSet};

use cadcraft_doc::Handle;
use cadcraft_geom::{Bounds2, Vec2, region};

use super::arcs::Piece;
use crate::{EngineError, Result};

/// How many windows are searched around a pick point before the whole space: each is twice
/// the one before, so 12 windows are 11 doublings.
const WINDOW_STEPS: u32 = 12;

/// How many times the first window may halve when its curves are over the search's cap.
const MAX_HALVINGS: u32 = 64;

/// How many sizes are tried between a window whose boundary isn't settled and the next one, over
/// the search's cap.
const MAX_BETWEEN: u32 = 5;

/// Upper bound on the end pairs compared when grouping ends; past it the window grows.
const MAX_END_PAIRS: usize = 5_000_000;

/// Bound on the grid cell coordinates when grouping ends (2^52), so neighbours are exact.
const MAX_CELL: f64 = 4_503_599_627_370_496.0;

/// Upper bound on the work for `snap_ends`' reach: an (end, curve outside the window) bounds
/// test per curve, plus one per point of the curves whose bounds pass; past it the window
/// grows.
const MAX_SNAP_CHECKS: usize = 20_000_000;

/// Upper bound on the (segment, bridge) and (bridge, bridge) crossing tests for the bridges
/// that come near the boundary; past it the window grows.
const MAX_BRIDGE_CHECKS: usize = 20_000_000;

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
    // The gap `region::build_gap` bridges: none unless it is finite and over the vertex tolerance.
    let bridged = if gap.is_finite() && gap > tol { gap } else { 0.0 };
    let reach = bridged + 2.0 * o.ftol + 2.0 * tol;
    // The last window's search: its curves (indices into `o.polys`), as searched, and the
    // boundary found among them.
    let mut last: Option<(Vec<usize>, Vec<Vec<Vec2>>, Option<region::Boundary>)> = None;
    // Whether a window held any curve. A boundary around the point crosses the horizontal line
    // through it on both sides, within the space's width of each other, so with no curve
    // within half the space's size of the point there is none.
    let mut near_curves = false;
    let square = |r: f64| Bounds2::new(p - Vec2::new(r, r), p + Vec2::new(r, r));
    // The curves with a point or a segment in the window: a long curve's bounds can hold the
    // point while the curve passes far from it.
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
            // The windows from that one down, small ones first, as for a space of its size, and
            // last the smallest window known to be over the cap: every larger one is too, and the
            // sizes between two windows are tried below it.
            radii = self::radii(2.0 * r).chain([2.0 * r]).filter(|r| r.is_finite() && *r > 0.0).collect();
        }
    }
    // The half-size of the smallest window that holds the boundary `b` grown by `reach`
    // (a little more, so rounding in `square` can't leave it out).
    let fit = |b: &region::Boundary| {
        let near = Bounds2::from_points(b.outer.iter().copied()).expand(reach);
        let f = [p.x - near.min.x, near.max.x - p.x, p.y - near.min.y, near.max.y - p.y].into_iter().fold(0.0, f64::max);
        f + 4.0 * f64::EPSILON * (f + p.x.abs().max(p.y.abs()))
    };
    // The sizes tried between two windows, and the last searched window's half-size.
    let mut between = 0;
    let mut prev = 0.0;
    let mut i = 0;
    while let Some(&r) = radii.get(i) {
        i += 1;
        let w = square(r);
        let used = curves_in(&w);
        near_curves |= !used.is_empty();
        // A window holding every curve is the whole space, searched below, unless it is over the
        // cap: then the fitted window still comes first.
        let every = used.len() == o.polys.len();
        // The curves only grow with the window: the same number is the same curves and the
        // same search, but the larger window can settle its boundary.
        let grew = last.as_ref().is_none_or(|(u, ..)| u.len() != used.len());
        if every || grew {
            // Counted before snapping, which can add vertices here that the whole space doesn't.
            // Over the cap, `snap_ends` leaves the curves as drawn and the search refuses them,
            // so they aren't copied. Every larger window holds these curves too, and so does the
            // whole space, whose search refuses them too.
            if raw_segments(o, &used, tol) > region::MAX_SEGMENTS {
                // The last window found a boundary that wasn't settled in it, and doubling skipped
                // every size between: try the smallest window that holds it, and when that was
                // tried, or held it already, one halfway to this window. A boundary that needs
                // this window or more can't settle in a smaller one.
                if between < MAX_BETWEEN
                    && let Some((_, _, Some(b))) = &last
                    && let f = fit(b)
                    && f < r
                    && let next = if f > prev { f } else { prev + (r - prev) / 2.0 }
                    && next > prev
                    && next < r
                {
                    between += 1;
                    radii.insert(i - 1, next);
                    i -= 1;
                    continue;
                }
                return Err(too_many());
            }
            if every {
                break;
            }
            let polys = snapped(o, &used, tol);
            let b = region::boundary_at_gap(&polys, p, tol, gap);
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
        prev = r;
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

/// True when a finite point or a finite segment of `pl` lies in `w` at least in part. A finite
/// end next to an unusable point has no segment, but `snap_ends` still snaps it.
fn reaches_into(pl: &[Vec2], w: &Bounds2) -> bool {
    pl.iter().any(|q| q.is_finite() && w.contains(*q))
        || pl.windows(2).any(|s| match s {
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
    // An island is a group of curves not joined to the outer loop. A curve outside the window
    // can join one to it (with a gap tolerance, through a bridge it crosses without a vertex),
    // unless every curve of the group stays farther than `reach` inside the window.
    let inner = w.expand(-reach);
    // A curve split by an unusable point can be in more than one island: check it once.
    let mut checked = HashSet::new();
    for island in &b.islands {
        for k in &island.sources {
            if !checked.insert(*k) {
                continue;
            }
            let pl = polys.get(*k)?;
            if !pl.iter().all(|q| inner.contains(*q)) {
                return None;
            }
        }
    }
    // No bridges: as `region::build_gap` decides.
    if !(gap.is_finite() && gap > tol) {
        return Some(near);
    }
    // Groups of curves on either side of a bridge crossing near the boundary count as part of
    // it for the checks below.
    let zone = near.union(&bridge_crossers(b, polys, near, inner, tol, gap)?.expand(reach));
    // The ends `build_gap` bridges: vertices with one edge in the search's graph.
    let ends = region::free_ends(polys, tol)?;
    let chained = ends_stay_inside(&ends, zone, inner, reach)?;
    Some(zone.union(&chained.expand(reach)))
}

/// The bounds of the groups of curves in `polys` (connected in the search's graph) on either
/// side of a crossing of a bridge that meets `near`, when each lies inside `inner`; `None` when
/// one doesn't, or when the tests run out of budget. A bridge crosses curves without a vertex,
/// so a face traced through it can leave the outer loop or an island, and outside the window
/// be joined to curves that change the face traced around the point. Both groups count, the
/// segment's and the bridge's, except the bridge's when it is one of the outer loop's own (its
/// group is the boundary's, traced the same in the window); for two bridges crossing, each
/// one's group but the outer loop's. A bridge's end has one edge in the search's graph, so only
/// that edge's curve can end there.
fn bridge_crossers(b: &region::Boundary, polys: &[Vec<Vec2>], near: Bounds2, inner: Bounds2, tol: f64, gap: f64) -> Option<Bounds2> {
    let n = b.outer.len();
    let outer: Vec<(Vec2, Vec2)> = b
        .outer_edges
        .iter()
        .enumerate()
        .filter(|(_, e)| e.is_none())
        .filter_map(|(i, _)| Some((*b.outer.get(i)?, *b.outer.get((i + 1) % n)?)))
        .collect();
    // The outer loop's bridges by their ends, either way round. Ends are compared exactly, as
    // `==` does (`+ 0.0` makes -0.0 the same key as 0.0; the graph's points are finite).
    let key = |q: Vec2| ((q.x + 0.0).to_bits(), (q.y + 0.0).to_bits());
    let outer: HashSet<_> = outer.iter().flat_map(|&(c, d)| [(key(c), key(d)), (key(d), key(c))]).collect();
    let groups = region::curve_groups(polys, tol, gap)?;
    // Every bridge: its group, and whether it is one of the outer loop's.
    let all: Vec<(region::GapBridge, usize, bool)> = groups
        .iter()
        .enumerate()
        .flat_map(|(gi, g)| g.bridges.iter().map(move |br| (*br, gi)))
        .map(|(br, gi)| {
            let [u, v] = br.ends;
            (br, gi, outer.contains(&(key(u), key(v))))
        })
        .collect();
    // The bridges that meet `near`.
    let bridges: Vec<(usize, (region::GapBridge, usize, bool))> =
        all.iter().copied().enumerate().filter(|(_, (br, _, _))| Bounds2::from_points(br.ends).intersects(&near)).collect();
    let mut out = Bounds2::EMPTY;
    if bridges.is_empty() {
        return Some(out);
    }
    // A curve can be in more than one group (`region::curve_groups`).
    let mut groups_of: Vec<Vec<usize>> = vec![Vec::new(); polys.len()];
    for (gi, g) in groups.iter().enumerate() {
        for &k in &g.curves {
            groups_of.get_mut(k)?.push(gi);
        }
    }
    let mut needed = vec![false; groups.len()];
    let mut budget = MAX_BRIDGE_CHECKS;
    for (k, pl) in polys.iter().enumerate() {
        for s in pl.windows(2) {
            budget = budget.checked_sub(bridges.len())?;
            let [a, c] = s else { continue };
            for &(_, (br, bg, of_loop)) in &bridges {
                let ([u, v], [ou, ov]) = (br.ends, br.owners);
                if !crosses_bridge(*a, *c, (u, ou == Some(k)), (v, ov == Some(k)), tol) {
                    continue;
                }
                let gs = groups_of.get(k)?;
                budget = budget.checked_sub(gs.len())?;
                for &gi in gs {
                    *needed.get_mut(gi)? = true;
                }
                if !of_loop {
                    *needed.get_mut(bg)? = true;
                }
            }
        }
    }
    // Bridges crossing each other (they have no ends in common): each group but the outer
    // loop's leaves through the other bridge.
    for &(i, (br, bg, of_loop)) in &bridges {
        budget = budget.checked_sub(all.len())?;
        let [u, v] = br.ends;
        for (j, &(other, og, other_of_loop)) in all.iter().enumerate() {
            let [a, c] = other.ends;
            if j == i || !crosses_bridge(a, c, (u, false), (v, false), tol) {
                continue;
            }
            if !of_loop {
                *needed.get_mut(bg)? = true;
            }
            if !other_of_loop {
                *needed.get_mut(og)? = true;
            }
        }
    }
    // A curve can be in more than one group: check it once.
    let mut checked = HashSet::new();
    for (g, _) in groups.iter().zip(&needed).filter(|(_, needed)| **needed) {
        for &k in &g.curves {
            if !checked.insert(k) {
                continue;
            }
            for q in polys.get(k).into_iter().flatten() {
                if !inner.contains(*q) {
                    return None;
                }
                out.add(*q);
            }
        }
    }
    Some(out)
}

/// True when the segment `a`-`b` meets the bridge from `c.0` to `d.0` other than by ending
/// within `tol` of one of the bridge's ends where it may (`c.1`, `d.1`: the segment is of the
/// curve whose edge in the search's graph ends there). Any other contact is a crossing without
/// a vertex. On one line, they meet unless the part they share lies within `tol` of such an
/// end; anything not finite counts as meeting.
fn crosses_bridge(a: Vec2, b: Vec2, c: (Vec2, bool), d: (Vec2, bool), tol: f64) -> bool {
    let ((c, own_c), (d, own_d)) = (c, d);
    if !Bounds2::new(a, b).intersects(&Bounds2::new(c, d)) {
        return false;
    }
    let side = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
    let (s1, s2, s3, s4) = (side(c, d, a), side(c, d, b), side(a, b, c), side(a, b, d));
    if [s1, s2, s3, s4].iter().any(|x| x.is_nan()) {
        return true;
    }
    // Not NaN here.
    let zero = |x: f64| x == 0.0;
    if zero(s1) && zero(s2) {
        // On one line: the part of `a`-`b` on the bridge, as parameters along it.
        let dir = d - c;
        let len2 = dir.dot(dir);
        if len2.is_nan() || len2 <= 0.0 {
            return true;
        }
        let (ta, tb) = ((a - c).dot(dir) / len2, (b - c).dot(dir) / len2);
        let (lo, hi) = (ta.min(tb).max(0.0), ta.max(tb).min(1.0));
        if lo > hi {
            return false;
        }
        let (x, y) = (c + dir * lo, c + dir * hi);
        let at = |e: Vec2, own: bool| own && x.near(e, tol) && y.near(e, tol) && (a.near(e, tol) || b.near(e, tol));
        return !(at(c, own_c) || at(d, own_d));
    }
    let apart = |x: f64, y: f64| (x > 0.0 && y > 0.0) || (x < 0.0 && y < 0.0);
    if apart(s1, s2) || apart(s3, s4) {
        return false;
    }
    // Where they meet on `a`-`b`: an end of it on the bridge's line, or the crossing.
    let t = if zero(s1) {
        0.0
    } else if zero(s2) {
        1.0
    } else {
        s1 / (s1 - s2)
    };
    let x = a + (b - a) * t;
    let at = |e: Vec2, own: bool| own && x.near(e, tol) && (a.near(e, tol) || b.near(e, tol));
    !(at(c, own_c) || at(d, own_d))
}

/// True when `snap_ends` moves the searched curves in `zone` (from [`settled`]) the same way in
/// the window `w` as in the whole space. It works from the curves as drawn (`used`; `polys` are
/// them as the window snapped them), one end at a time: an end goes to the nearest curve
/// within the flattening tolerance, and a vertex is inserted on that curve where it lands.
/// The whole space differs only through curves outside the window (`outside` gives their
/// bounds and indices into `o.polys`). For every end segment of a searched open curve that
/// comes near `zone`:
///
/// - no curve outside the window is within `slack` (twice the flattening tolerance plus twice
///   the vertex tolerance, twice the distance an end can snap) of the end, so the end goes
///   where it goes in the window;
/// - if the end moves, no curve outside the window is within `slack` of the segment.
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
            let reach = if moved { seg.expand(slack) } else { Bounds2::from_points([e]).expand(slack) };
            // A curve outside the window has no point or segment in it, so none can reach into
            // a box that lies inside the window.
            if w.contains_box(&reach) {
                continue;
            }
            let curves = far.get_or_insert_with(&outside);
            let Some(left) = budget.checked_sub(curves.len()) else { return false };
            budget = left;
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
fn ends_stay_inside(ends: &[Vec2], near: Bounds2, inner: Bounds2, reach: f64) -> Option<Bounds2> {
    if !(reach.is_finite() && reach > 0.0) {
        return None;
    }
    let origin = near.min;
    // Cells are keyed by their rounded-down coordinates as floats, kept below 2^52 so that a
    // neighbour's coordinate (one more or less) is exact; past that the window grows.
    // (`+ 0.0` turns -0.0 into 0.0, so equal cells have equal bits.)
    let cell = |q: Vec2| (((q.x - origin.x) / reach).floor() + 0.0, ((q.y - origin.y) / reach).floor() + 0.0);
    let key = |x: f64, y: f64| (x.to_bits(), y.to_bits());
    let mut grid: HashMap<(u64, u64), Vec<usize>> = HashMap::new();
    for (i, q) in ends.iter().enumerate() {
        let (cx, cy) = cell(*q);
        if !(cx.abs() < MAX_CELL && cy.abs() < MAX_CELL) {
            return None;
        }
        grid.entry(key(cx, cy)).or_default().push(i);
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
        for dx in [-1.0, 0.0, 1.0] {
            for dy in [-1.0, 0.0, 1.0] {
                let Some(list) = grid.get(&key(cx + dx, cy + dy)) else { continue };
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

    #[test]
    fn a_finite_end_beside_an_unusable_point_is_searched_in_the_window() {
        // As above, but the curve that inserts a vertex on the line lies inside the window and
        // has only one usable point, its end: no segment, yet `snap_ends` snaps it, so the
        // window must search it too.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0), v(0.0, 0.0)],
            vec![v(-30.0, -4.0), v(9.995, 4.0)],
            vec![v(5.0, 3.007), v(f64::NAN, f64::NAN)],
            vec![v(5000.0, 5000.0), v(5001.0, 5000.0)],
        ];
        let o = loose(polys, 0.01);
        // The far line keeps the first window from holding every curve, so the window search
        // itself settles (with the end's curve) rather than falling back to the whole space.
        assert_eq!(agree(&o, v(2.0, 8.0), 1e-9, 0.0, [19.0, 1000.0]), Some(3));
    }

    #[test]
    fn a_window_holding_every_curve_over_the_cap_tries_the_fitted_window_first() {
        // A room found in the first window that doesn't fit in it, and a crowd over the cap 1
        // unit past it; the doubled window holds every curve. The window that just holds the
        // room is tried before answering "Too many objects", with no curve beyond the crowd.
        let crowd = (0..70_000u32).map(|i| {
            let (x, y) = (11.0 + f64::from(i % 500) * 0.002, f64::from(i / 500) * 0.07);
            vec![v(x, y), v(x + 0.001, y)]
        });
        let polys = room_and(crowd);
        assert!(raw_segments(&loose(polys.clone(), 1e-9), &(0..polys.len()).collect::<Vec<_>>(), 1e-9) > region::MAX_SEGMENTS);
        let o = loose(polys, 1e-9);
        let found = boundary_near(&o, v(4.0, 5.0), 1e-9, 0.0, [5.5, 11.0]).unwrap();
        assert_eq!(found.used, vec![0]);
        let b = Bounds2::from_points(found.boundary.outer.iter().copied());
        assert_eq!((b.min, b.max), (v(0.0, 0.0), v(10.0, 10.0)));
    }

    /// The room (0, 0)-(10, 10), and `n` lines that don't touch it.
    fn room_and(lines: impl IntoIterator<Item = Vec<Vec2>>) -> Vec<Vec<Vec2>> {
        let mut polys = vec![vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0), v(0.0, 0.0)]];
        polys.extend(lines);
        polys
    }

    #[test]
    fn a_boundary_that_misses_a_window_settles_in_one_just_large_enough() {
        // The room is found in the first window but doesn't fit in it, and the doubled window
        // takes in a crowd over the cap 1 unit past the room. The window that just holds the
        // room is tried between them and settles it.
        let crowd = (0..70_000u32).map(|i| {
            let (x, y) = (11.0 + f64::from(i % 500) * 0.005, -5.0 + f64::from(i / 500) * 0.12);
            vec![v(x, y), v(x, y + 0.1)]
        });
        let mut polys = room_and([]);
        polys.extend(crowd);
        // Outside every window, so none of them holds every curve.
        polys.push(vec![v(500.0, 500.0), v(501.0, 500.0)]);
        let o = loose(polys, 1e-4);
        let p = v(4.0, 4.0);
        assert!(raw_segments(&o, &(0..o.polys.len()).collect::<Vec<_>>(), 1e-9) > region::MAX_SEGMENTS);
        let f = boundary_near(&o, p, 1e-9, 0.0, [5.0, 10.0, 1000.0]).unwrap();
        assert_eq!(f.used, vec![0]);
    }

    #[test]
    fn a_room_that_fits_a_window_unsettled_settles_in_a_size_before_the_crowd() {
        // The room fits in the first window, but a line from its wall ends on a curve just
        // outside, so it isn't settled there. The doubled window takes in a crowd over the cap.
        // A size between holds that curve and not the crowd.
        let mut polys = room_and([vec![v(10.0, 5.0), v(11.5, 5.0)], vec![v(11.5, 4.0), v(11.5, 6.0)]]);
        polys.extend((0..70_000u32).map(|i| {
            let (x, y) = (14.0 + f64::from(i % 500) * 0.005, -5.0 + f64::from(i / 500) * 0.12);
            vec![v(x, y), v(x, y + 0.1)]
        }));
        // Outside every window, so none of them holds every curve.
        polys.push(vec![v(500.0, 500.0), v(501.0, 500.0)]);
        let few = loose(polys.iter().take(3).cloned().collect(), 1e-4);
        let o = loose(polys, 1e-4);
        let p = v(5.0, 5.0);
        let room = normal(&boundary_near(&few, p, 1e-9, 0.0, []).unwrap());
        // A far curve can make the first window much larger than the one the search starts from.
        for radii in [[6.0, 12.0, 1000.0], [384.0, 768.0, 1000.0]] {
            let f = boundary_near(&o, p, 1e-9, 0.0, radii).unwrap();
            assert_eq!(normal(&f), room, "the room, as without the crowd, windows {radii:?}");
        }
        // A crowd right behind that curve leaves no such size: still refused.
        let mut polys = few.polys;
        polys.extend((0..70_000u32).map(|i| {
            let (x, y) = (11.5 + f64::from(i % 500) * 1e-4, -5.0 + f64::from(i / 500) * 0.12);
            vec![v(x, y), v(x, y + 0.1)]
        }));
        polys.push(vec![v(500.0, 500.0), v(501.0, 500.0)]);
        let e = boundary_near(&loose(polys, 1e-4), p, 1e-9, 0.0, [6.0, 12.0, 1000.0]).unwrap_err();
        assert_eq!(e.to_string(), too_many().to_string());
    }

    #[test]
    fn an_island_joined_to_the_room_outside_the_window_is_not_settled() {
        // HPGAPTOL 1. The room's right side has a gap, bridged in both searches. A square inside
        // has a tail that leaves through the gap (crossing the bridge, which makes no vertex)
        // and ends on a line far outside the window that touches the room's bottom. In the
        // window the square is an island; in the whole space the tail joins it to the room.
        let polys = vec![
            vec![v(0.0, 0.0), v(1000.0, 0.0)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 4.6)],
            vec![v(10.0, 10.0), v(10.0, 5.4)],
            vec![v(4.0, 4.0), v(6.0, 4.0)],
            vec![v(6.0, 4.0), v(6.0, 6.0)],
            vec![v(6.0, 6.0), v(4.0, 6.0)],
            vec![v(4.0, 6.0), v(4.0, 4.0)],
            vec![v(6.0, 5.0), v(15.0, 5.0), v(15.0, 50.0), v(500.0, 50.0)],
            vec![v(500.0, 50.0), v(500.0, 0.0)],
        ];
        let o = loose(polys, 1e-4);
        let p = v(2.0, 2.0);
        let whole = boundary_near(&o, p, 1e-9, 1.0, []).unwrap();
        assert!(whole.boundary.islands.is_empty(), "the tail joins the square to the room");
        agree(&o, p, 1e-9, 1.0, radii(1050.0));
    }

    #[test]
    fn a_line_through_the_room_s_bridge_joined_outside_the_window_is_not_settled() {
        // HPGAPTOL 1. The room's right side has a gap, bridged. A line from inside the room
        // leaves through the gap without touching the room and crosses a large square far
        // outside the window. In the window the line dangles; in the whole space the face
        // traced from it runs round the square, which the point lies in.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 4.6)],
            vec![v(10.0, 10.0), v(10.0, 5.4)],
            vec![v(7.0, 5.3), v(40.0, -1.3)],
            vec![v(30.0, 20.0), v(-20.0, 20.0), v(-20.0, -20.0), v(30.0, -20.0), v(30.0, 20.0)],
        ];
        let o = loose(polys, 1e-4);
        let p = v(5.0, 5.0);
        let whole = boundary_near(&o, p, 1e-9, 1.0, []).unwrap();
        let wb = Bounds2::from_points(whole.boundary.outer.iter().copied());
        assert!(wb.width() > 10.0, "the whole space's face is not the room: {wb:?}");
        agree(&o, p, 1e-9, 1.0, radii(100.0));
    }

    #[test]
    fn a_bridge_crossing_group_bridged_inside_the_window_is_not_settled() {
        // HPGAPTOL 1. A line crosses the room's bridge and ends far up, 0.92 from the end of a
        // line that crosses a loop around everything, whose other end is 0.64 from a third
        // line's. In the whole space a line outside the window takes that third line's end
        // first, the two far ends bridge, and the face around the point is the loop.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 4.6)],
            vec![v(10.0, 10.0), v(10.0, 5.4)],
            vec![v(6.0, 4.8), v(14.0, 5.2), v(14.0, 43.8)],
            vec![v(-30.0, -30.0), v(30.0, -30.0), v(30.0, 50.0), v(-30.0, 50.0), v(-30.0, -30.0)],
            vec![v(13.3, 44.4), v(13.3, 51.0)],
            vec![v(11.5, 44.8), v(12.8, 44.8)],
            vec![v(12.5, 45.4), v(12.5, 47.0)],
        ];
        let o = loose(polys, 1e-4);
        let p = v(5.0, 4.9);
        let whole = boundary_near(&o, p, 1e-9, 1.0, []).unwrap();
        let wb = Bounds2::from_points(whole.boundary.outer.iter().copied());
        assert!(wb.width() > 10.0, "the whole space's face is not the room: {wb:?}");
        agree(&o, p, 1e-9, 1.0, [20.0, 40.0]);
    }

    #[test]
    fn a_line_passing_a_bridge_s_end_without_a_vertex_is_not_settled() {
        // HPGAPTOL 1, vertex tolerance 1e-6. A line runs 2e-7 above the end of the gap's lower
        // wall: within the vertex tolerance of the bridge's end, but past the wall's end, so not
        // split there. It crosses a large square outside the window, which the point lies in.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 4.6)],
            vec![v(10.0, 10.0), v(10.0, 5.4)],
            vec![v(7.0, 4.0), v(7.0, 4.600_000_2), v(40.0, 4.600_000_2)],
            vec![v(30.0, 20.0), v(-20.0, 20.0), v(-20.0, -20.0), v(30.0, -20.0), v(30.0, 20.0)],
        ];
        let o = loose(polys, 1e-9);
        let p = v(5.0, 4.3);
        let whole = boundary_near(&o, p, 1e-6, 1.0, []).unwrap();
        let wb = Bounds2::from_points(whole.boundary.outer.iter().copied());
        assert!(wb.width() > 10.0, "the whole space's face is not the room: {wb:?}");
        agree(&o, p, 1e-6, 1.0, radii(100.0));
    }

    #[test]
    fn a_closed_group_through_the_room_s_bridge_crossed_outside_the_window_is_not_settled() {
        // HPGAPTOL 1. A line from inside the room leaves through the gap and ends on a long
        // rectangle beside it, so its group's only free end is inside the room. Outside the
        // window a loop round everything crosses the rectangle, and in the whole space the face
        // around the point is not the room.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 4.6)],
            vec![v(10.0, 10.0), v(10.0, 5.4)],
            vec![v(7.0, 5.3), v(15.0, 4.0)],
            vec![v(15.0, 0.0), v(200.0, 0.0), v(200.0, 8.0), v(15.0, 8.0), v(15.0, 0.0)],
            vec![v(150.0, 4.0), v(150.0, 100.0), v(-100.0, 100.0), v(-100.0, -100.0), v(150.0, -100.0), v(150.0, 4.0)],
        ];
        let o = loose(polys, 1e-9);
        let p = v(5.0, 5.0);
        let whole = boundary_near(&o, p, 1e-9, 1.0, []).unwrap();
        let wb = Bounds2::from_points(whole.boundary.outer.iter().copied());
        assert!(wb.width() > 10.0, "the whole space's face is not the room: {wb:?}");
        agree(&o, p, 1e-9, 1.0, radii(100.0));
    }

    #[test]
    fn a_gap_at_a_corner_of_connected_linework_settles() {
        // HPGAPTOL 1. The gap cuts a corner, so the bridge is diagonal and each wall meets it
        // only at its end. The left wall runs on out of the window, and a hook hangs from the
        // floor, partly inside the bridge's bounds, without crossing it: the window settles.
        let polys = vec![
            vec![v(0.0, -1000.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 10.0), v(10.0, 0.5)],
            vec![v(0.0, 0.0), v(9.5, 0.0)],
            vec![v(9.2, 0.0), v(9.2, -3.0), v(9.9, -3.0), v(9.9, 0.1), v(9.95, 0.1), v(9.95, -3.5)],
            vec![v(500.0, 500.0), v(501.0, 500.0)],
        ];
        let o = loose(polys, 1e-9);
        let n = agree(&o, v(5.0, 5.0), 1e-9, 1.0, [8.0, 2000.0]);
        assert!(n.is_some_and(|n| n < o.polys.len()), "{n:?}");
    }

    #[test]
    fn many_snapped_ends_inside_the_window_do_not_use_up_the_snap_check() {
        // 120 ticks inside a room stop 5e-4 short of its floor, so each snaps onto it (the
        // flattening tolerance is 1e-3), next to the boundary but well inside the window. With
        // 200,000 curves outside the window, checking each snapped end against every one of
        // them is past the budget; none can reach a box inside the window, so the window
        // settles.
        let mut polys = vec![vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0), v(0.0, 0.0)]];
        let ticks = 120;
        for i in 0..ticks {
            let x = 0.5 + 0.075 * i as f64;
            polys.push(vec![v(x, 5e-4), v(x, 0.3)]);
        }
        let far = 200_000;
        for k in 0..far {
            let (x, y) = (1000.0 + (k % 1000) as f64, 1000.0 + (k / 1000) as f64);
            polys.push(vec![v(x, y), v(x + 0.5, y)]);
        }
        assert!(ticks * far > MAX_SNAP_CHECKS);
        let o = loose(polys, 1e-3);
        let found = boundary_near(&o, v(5.0, 5.0), 1e-9, 0.0, [20.0]).unwrap();
        assert!(found.used.len() <= 1 + ticks, "{}", found.used.len());
    }

    #[test]
    fn bridge_tests_past_their_budget_do_not_settle() {
        // HPGAPTOL 1. A dashed room: 2,000 dashes, so 2,000 bridges on its outer loop. With
        // over 10,000 more segments in the window, testing every segment against every bridge
        // is past the budget, so the small window doesn't settle and the search goes on to the
        // window that holds every curve, which is the whole space.
        let n = 500;
        let mut polys = Vec::new();
        for side in 0..4 {
            for i in 0..n {
                let (t0, t1) = (100.0 * i as f64 / n as f64, 100.0 * (i as f64 + 0.8) / n as f64);
                let (a, b) = match side {
                    0 => (v(t0, 0.0), v(t1, 0.0)),
                    1 => (v(100.0, t0), v(100.0, t1)),
                    2 => (v(100.0 - t0, 100.0), v(100.0 - t1, 100.0)),
                    _ => (v(0.0, 100.0 - t0), v(0.0, 100.0 - t1)),
                };
                polys.push(vec![a, b]);
            }
        }
        // A sparse serpentine beside the room: 101 rows of 101 points, 0.8 apart along a row.
        let serpentine = (0..101).flat_map(|row| {
            (0..101).map(move |k| {
                let col = if row % 2 == 0 { k } else { 100 - k };
                v(110.0 + 0.8 * col as f64, -100.0 + 2.0 * row as f64)
            })
        });
        polys.push(serpentine.collect());
        polys.push(vec![v(5000.0, 5000.0), v(5001.0, 5000.0)]);
        let segs: usize = polys.iter().map(|pl| pl.len() - 1).sum();
        assert!(4 * n * segs > MAX_BRIDGE_CHECKS, "{segs}");
        let o = loose(polys, 1e-9);
        let found = boundary_near(&o, v(50.0, 50.0), 1e-9, 1.0, [200.0, 20_000.0]).unwrap();
        assert_eq!(found.used.len(), o.polys.len());
        assert!(found.boundary.outer_edges.iter().filter(|e| e.is_none()).count() >= 4 * n - 1);
    }

    #[test]
    fn only_the_loop_s_own_curve_may_end_at_a_bridge_s_end() {
        // On the bridge's line, a segment that ends within the vertex tolerance of the bridge's
        // end touches it the same way whoever's it is; only the curve whose edge ends there is
        // joined to it, so for any other curve it is a crossing. Also across the bridge.
        let (c, d) = (v(10.0, 4.6), v(10.0, 5.4));
        let along = (v(10.0, 3.0), v(10.0, 4.600_000_8));
        let across = (v(7.0, 4.600_000_8), v(10.0, 4.600_000_8));
        for (a, b) in [along, across] {
            assert!(!crosses_bridge(a, b, (c, true), (d, false), 1e-6), "{a:?}-{b:?}");
            assert!(crosses_bridge(a, b, (c, false), (d, false), 1e-6), "{a:?}-{b:?}");
            assert!(crosses_bridge(a, b, (c, false), (d, true), 1e-6), "{a:?}-{b:?}");
        }
    }

    #[test]
    fn a_bridge_between_other_curves_across_a_closed_room_s_wall_is_not_settled() {
        // A closed room, a polyline inside it whose ends stop 0.2 short of two of its walls, and
        // two lines outside whose ends stop 0.2 past them: with HPGAPTOL 1 both gaps are bridged
        // across the walls, which have no vertex there. In the window the polyline is a tree
        // and the face around the point is the room. A polyline outside the window joins the
        // two lines' far ends, so in the whole space the polyline, the bridges and the lines
        // close a face around the point.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0), v(0.0, 0.0)],
            vec![v(8.0, 9.8), v(8.0, 3.0), v(0.2, 3.0)],
            vec![v(8.0, 10.2), v(8.0, 17.0), v(8.0, 30.0)],
            vec![v(-0.2, 3.0), v(-8.0, 3.0), v(-30.0, 3.0)],
            vec![v(8.0, 30.0), v(-30.0, 30.0), v(-30.0, 3.0)],
        ];
        let o = loose(polys, 1e-4);
        let p = v(2.0, 5.0);
        let whole = boundary_near(&o, p, 1e-9, 1.0, []).unwrap();
        let wb = Bounds2::from_points(whole.boundary.outer.iter().copied());
        assert!(wb.width() > 10.0, "the whole space's face is not the room: {wb:?}");
        agree(&o, p, 1e-9, 1.0, [14.0]);
    }

    #[test]
    fn a_bridge_across_a_bridged_gap_in_a_room_s_wall_is_not_settled() {
        // As `a_bridge_between_other_curves_across_a_closed_room_s_wall_is_not_settled`, but
        // the room has a 0.4 gap in its top and bottom walls, bridged first (its ends come first
        // in x order and are nearest each other), and the polyline inside leaves through those
        // gaps: its bridges cross the room's bridges, not a wall.
        let polys = vec![
            vec![v(2.2, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(8.2, 10.0)],
            vec![v(7.8, 10.0), v(0.0, 10.0), v(0.0, 0.0), v(1.8, 0.0)],
            vec![v(8.0, 9.55), v(8.0, 3.0), v(2.0, 3.0), v(2.0, 0.45)],
            vec![v(8.0, 10.45), v(8.0, 17.0), v(8.0, 30.0)],
            vec![v(2.0, -0.45), v(2.0, -7.0), v(2.0, -30.0)],
            vec![v(8.0, 30.0), v(-30.0, 30.0), v(-30.0, -30.0), v(2.0, -30.0)],
        ];
        let o = loose(polys, 1e-4);
        let p = v(5.0, 5.0);
        let whole = boundary_near(&o, p, 1e-9, 1.0, []).unwrap();
        let wb = Bounds2::from_points(whole.boundary.outer.iter().copied());
        assert!(wb.width() > 10.0, "the whole space's face is not the room: {wb:?}");
        agree(&o, p, 1e-9, 1.0, [14.0]);
    }

    #[test]
    fn an_island_whose_bridge_crosses_the_room_s_bridge_is_not_settled() {
        // A square inside a room with a 0.9 gap in its right wall. A tail from the square stops
        // 0.2 short of a line outside, and that bridge crosses the room's. In the window a far
        // end of the line is bridged to a far end of the room, so the square is joined to the
        // room; in the whole space a line outside every window takes that end first, and the
        // square is an island.
        let polys = vec![
            vec![v(0.0, 0.0), v(1000.0, 0.0), v(1000.0, 29.5)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 4.1)],
            vec![v(10.0, 10.0), v(10.0, 5.0)],
            vec![v(4.0, 4.0), v(6.0, 4.0)],
            vec![v(6.0, 4.0), v(6.0, 6.0)],
            vec![v(6.0, 6.0), v(4.0, 6.0)],
            vec![v(4.0, 6.0), v(4.0, 4.0)],
            vec![v(6.0, 5.0), v(9.9, 4.4)],
            vec![v(10.1, 4.4), v(20.0, 4.4), v(20.0, 30.0), v(1000.0, 30.0)],
            vec![v(999.6, 30.3), v(999.6, 40.0)],
        ];
        let o = loose(polys, 1e-4);
        let p = v(2.0, 2.0);
        let whole = boundary_near(&o, p, 1e-9, 1.0, []).unwrap();
        assert_eq!(whole.boundary.islands.len(), 1, "the whole space finds the square as an island");
        agree(&o, p, 1e-9, 1.0, radii(1050.0));
    }

    #[test]
    fn a_line_with_a_vertex_beside_a_bridge_s_end_is_not_settled() {
        // As `a_line_passing_a_bridge_s_end_without_a_vertex_is_not_settled`, but the line has a
        // vertex 8e-7 from the bridge's end: within the vertex tolerance, yet in another merge
        // cell, so the line is not joined there. Only the wall whose edge ends there may end
        // there; the line crosses.
        let polys = vec![
            vec![v(0.0, 0.0), v(10.0, 0.0)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 4.6)],
            vec![v(10.0, 10.0), v(10.0, 5.4)],
            vec![v(7.0, 4.0), v(7.0, 4.600_000_8), v(10.0, 4.600_000_8), v(40.0, 4.600_000_8)],
            vec![v(30.0, 20.0), v(-20.0, 20.0), v(-20.0, -20.0), v(30.0, -20.0), v(30.0, 20.0)],
        ];
        let o = loose(polys, 1e-9);
        let p = v(5.0, 4.3);
        let whole = boundary_near(&o, p, 1e-6, 1.0, []).unwrap();
        let wb = Bounds2::from_points(whole.boundary.outer.iter().copied());
        assert!(wb.width() > 10.0, "the whole space's face is not the room: {wb:?}");
        agree(&o, p, 1e-6, 1.0, radii(100.0));
    }

    #[test]
    fn an_infinite_gap_tolerance_bridges_nothing_and_settles() {
        // `region::build_gap` bridges nothing when the gap isn't finite, so the window search
        // doesn't grow its reach by it: a closed room settles.
        let polys = vec![
            vec![v(0.0, -1000.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0), v(10.0, 0.0), v(0.0, 0.0)],
            vec![v(500.0, 500.0), v(501.0, 500.0)],
        ];
        let o = loose(polys, 1e-9);
        let n = agree(&o, v(5.0, 5.0), 1e-9, f64::INFINITY, [8.0, 2000.0]);
        assert!(n.is_some_and(|n| n < o.polys.len()), "{n:?}");
    }

    #[test]
    fn a_gap_in_a_straight_wall_of_connected_linework_settles() {
        // HPGAPTOL 1. The gap's walls lie on the bridge's line and touch it only at its ends, and
        // the room's floor runs on out of the window: the window settles.
        let polys = vec![
            vec![v(0.0, 0.0), v(1000.0, 0.0)],
            vec![v(0.0, 0.0), v(0.0, 10.0)],
            vec![v(0.0, 10.0), v(10.0, 10.0)],
            vec![v(10.0, 0.0), v(10.0, 4.6)],
            vec![v(10.0, 10.0), v(10.0, 5.4)],
            vec![v(500.0, 500.0), v(501.0, 500.0)],
        ];
        let o = loose(polys, 1e-4);
        let n = agree(&o, v(5.0, 5.0), 1e-9, 1.0, [8.0, 2000.0]);
        assert!(n.is_some_and(|n| n < o.polys.len()), "{n:?}");
    }

    #[test]
    fn ends_too_far_apart_for_exact_grid_cells_are_not_grouped() {
        // Cell coordinates past 2^52 would lose their neighbours; grouping gives up instead,
        // and the window grows.
        let near = Bounds2::new(v(-1.0, -1.0), v(1.0, 1.0));
        let inner = Bounds2::new(v(-1e21, -1e21), v(1e21, 1e21));
        assert!(ends_stay_inside(&[v(0.0, 0.0), v(5.0, 0.0)], near, inner, 1e-3).is_some());
        assert_eq!(ends_stay_inside(&[v(0.0, 0.0), v(1e20, 0.0)], near, inner, 1e-3), None);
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
        (super::super::outlines(d, &Space::Model, &[], None, ext), tol, ext.width() + ext.height())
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
