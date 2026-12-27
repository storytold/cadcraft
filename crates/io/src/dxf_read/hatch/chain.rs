//! Joining the edges of a HATCH edge path into loops.
//!
//! The DXF Reference lists a boundary path's edges one after another: group 72 gives each edge's
//! type, and the edge's own groups follow. Some files list the edges out of order, or store some
//! of them end to start. Read in file order, the vertex list of such a path jumps from edge to
//! edge, and the even-odd fill then fills the polygon those jumps make instead of the outline.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

use super::{PolyVertex, Vec2};

/// Points this close are one vertex where an edge meets the next. It is the tolerance the edge
/// readers used before edges were chained, so a path whose edges run on is read as before.
const SAME_POINT: f64 = 1e-9;

/// The share of a loop's extent within which two edge ends meet.
///
/// It only decides which edge follows which: no point is moved, and two ends that meet but
/// differ keep both points, so a real gap that small stays a segment of its own length. A
/// millionth is far above the rounding of the values a file stores (an arc's ends are computed
/// from its centre, radius and angles), and far below what a picture can show: a loop drawn
/// 10,000 pixels wide puts it at a hundredth of a pixel.
const MEET_SHARE: f64 = 1e-6;

/// The vertices of an edge path, from its edges in file order. Each edge is a range of `points`,
/// read on its own: its first point, the points between (a bulge on the vertex before each arc)
/// and its last point.
///
/// A path whose edges run on, each starting where the one before ends, is joined in file order,
/// as it always was. Otherwise the edges are chained into runs:
/// - A run starts with the first edge not yet used, as the file stores it.
/// - An edge with an end at the run's last point goes after it, turned around when that end is
///   its last point. Once none is left, an edge with an end at the run's first point goes before
///   it, turned around when that end is its first point. Of several, the one listed first.
/// - An edge that meets no run starts a new one.
///
/// Two ends meet when they are within the tolerance of each other (see [`MEET_SHARE`]). A loop
/// whose lookups pass their budget ([`CHECKS_PER_END`]) is joined in file order instead.
///
/// A closed run, one that ends where it starts, is a loop of its own. The runs left open make up
/// one loop together, in the order of their first edges, each joined straight to the next as a
/// path read in file order is (a path with missing edges then still closes as before). The vertex
/// list goes from the first loop's start to each later loop and back, and closes each later loop
/// straight from its last point to its first. An even-odd fill crosses each of those jumps
/// twice, so it fills each loop as a loop of its own.
pub(super) fn chain(points: &[PolyVertex], edges: &[Range<usize>]) -> Vec<PolyVertex> {
    chain_noting(points, edges, &mut false)
}

/// [`chain`], setting `left_out` when an edge is not in the vertices.
pub(super) fn chain_noting(points: &[PolyVertex], edges: &[Range<usize>], left_out: &mut bool) -> Vec<PolyVertex> {
    let mut out = Vec::with_capacity(points.len().saturating_add(edges.len()));
    let chained = Frame::of(points).and_then(|frame| arranged(&frame, points, edges).map(|result| (frame, result)));
    let Some((frame, (order, run_ends))) = chained else {
        for edge in edges {
            append(&mut out, edge_points(points, edge), false);
        }
        return out;
    };
    let span = |run: &[(usize, bool)]| {
        let first = run.first().and_then(|&(edge, turned)| placed_ends(points, edges, edge, turned))?;
        let last = run.last().and_then(|&(edge, turned)| placed_ends(points, edges, edge, turned))?;
        Some((first.0, last.1))
    };
    // Each loop as the runs it is made of, ranges of `order`.
    // Why: when valid closed loops exist, do not stitch disjoint open runs together into one
    // polygon, as that creates artificial diagonal jumps ("hatch spikes") across the drawing.
    let has_closed = run_ends
        .iter()
        .scan(0, |from, &to| {
            let run = *from..to;
            *from = to;
            let placed = order.get(run).unwrap_or_default();
            Some(span(placed).is_some_and(|(start, end)| end.near(start, frame.tol)) && run_has_area(points, edges, placed, frame.tol))
        })
        .any(|c| c);
    let mut loops: Vec<Vec<Range<usize>>> = Vec::new();
    let (mut open, mut from): (Option<usize>, usize) = (None, 0);
    for &to in &run_ends {
        let run = from..to;
        from = to;
        let closed = span(order.get(run.clone()).unwrap_or_default()).is_some_and(|(start, end)| end.near(start, frame.tol));
        if has_closed && !closed {
            let edge_count = run.len();
            if edge_count < 3 {
                continue;
            }
            loops.push(vec![run]);
            continue;
        }
        match open.and_then(|i| loops.get_mut(i)) {
            Some(runs) if !closed => runs.push(run),
            _ => {
                open = open.or((!closed).then_some(loops.len()));
                loops.push(vec![run]);
            }
        }
    }
    *left_out |= loops.iter().flatten().map(|run| run.len()).sum::<usize>() < edges.len();
    let mut anchor = None;
    for runs in &loops {
        let placed: Vec<(usize, bool)> = runs.iter().flat_map(|run| order.get(run.clone()).unwrap_or_default().iter().copied()).collect();
        let Some((start, end)) = span(&placed) else { continue };
        let later = anchor.is_some();
        if let Some(anchor) = anchor {
            extend(&mut out, std::iter::once(PolyVertex::new(anchor)));
        } else {
            anchor = Some(start);
        }
        for (edge, turned) in placed {
            append(&mut out, edges.get(edge).map_or(&[][..], |edge| edge_points(points, edge)), turned);
        }
        // Back at the exact start, even when the end is within the tolerance of it: the jump
        // back to the anchor then retraces the jump out.
        if later && end != start {
            extend(&mut out, std::iter::once(PolyVertex::new(start)));
        }
    }
    out
}

/// The runs [`chain`] makes of a path's edges: the order they are chained in, each edge with
/// whether it is turned around, and where each run ends in that list. `None` when `chain` leaves
/// the edges in file order: they run on and close, or they run on, are open and need no pruning,
/// or the lookups pass their budget ([`CHECKS_PER_END`]).
fn arranged(frame: &Frame, points: &[PolyVertex], edges: &[Range<usize>]) -> Option<(Vec<(usize, bool)>, Vec<usize>)> {
    if runs_on(points, edges, frame.tol) {
        if runs_on_closed(frame, points, edges) {
            return None;
        }
        let pruned = prune_spurs(frame, points, edges, CHECKS_PER_END)?;
        return runs(frame, points, edges, CHECKS_PER_END, Some(pruned));
    }
    let unpruned = runs(frame, points, edges, CHECKS_PER_END, None)?;
    Some(
        prune_spurs(frame, points, edges, CHECKS_PER_END)
            .and_then(|pruned| runs(frame, points, edges, CHECKS_PER_END, Some(pruned)))
            .unwrap_or(unpruned),
    )
}

/// Whether the last edge ends where the first starts.
fn runs_on_closed(frame: &Frame, points: &[PolyVertex], edges: &[Range<usize>]) -> bool {
    edges
        .first()
        .and_then(|e| ends(points, e))
        .zip(edges.last().and_then(|e| ends(points, e)))
        .is_some_and(|((start, _), (_, end))| end.near(start, frame.tol))
}

/// Whether the edges of a path meet end to end in closed runs, none left open, and go round
/// something. Three things are checked:
/// - The edges as listed chain ([`runs`]) into closed runs only.
/// - The edges as `chain` makes the loop of them, the one published, run on and close in file
///   order, or chain into closed runs only: a loop `chain` closes with a straight segment of its
///   own was not closed by its edges.
/// - With an edge listed more than once taken once, and dead ends left out ([`dead_ends`]), the
///   edges that remain have a run that doesn't lie along one line (a bow-tie's does not).
///
/// `splines` is a number for each edge (0 when it has none): an edge is a repeat only when its
/// points and its number are the same, so two splines read coarsely as one control polygon but
/// with other weights or knots stay two. `false` when the lookups pass their budget
/// ([`CHECKS_PER_END`]).
pub(super) fn closes(points: &[PolyVertex], edges: &[Range<usize>], splines: &[u64]) -> bool {
    let Some(frame) = Frame::of(points) else { return false };
    if !in_closed_runs(&frame, points, edges) {
        return false;
    }
    if !(runs_on(points, edges, frame.tol) && runs_on_closed(&frame, points, edges)) {
        let Some((order, run_ends)) = arranged(&frame, points, edges) else { return false };
        if !closed_runs(&frame, points, edges, &order, &run_ends) {
            return false;
        }
    }
    let mut seen = HashSet::new();
    let once: Vec<Range<usize>> = edges
        .iter()
        .enumerate()
        .filter(|&(i, edge)| seen.insert((either_way(edge_points(points, edge)), splines.get(i).copied())))
        .map(|(_, edge)| edge.clone())
        .collect();
    let Some(pruned) = dead_ends(&frame, points, &once, CHECKS_PER_END) else { return false };
    let left: Vec<Range<usize>> = once.iter().zip(&pruned).filter(|&(_, &pruned)| !pruned).map(|(edge, _)| edge.clone()).collect();
    // Each run on its own: runs that each go back and forth along a line, side by side, don't
    // go round anything together.
    let Some((order, run_ends)) = runs(&frame, points, &left, CHECKS_PER_END, None) else { return false };
    let mut from = 0;
    run_ends.into_iter().any(|to| {
        let run = order.get(from..to).unwrap_or_default();
        from = to;
        run_has_area(points, &left, run, frame.tol)
    })
}

/// Whether the edges chain ([`runs`]) into closed runs only. `false` when the lookups pass their
/// budget ([`CHECKS_PER_END`]).
fn in_closed_runs(frame: &Frame, points: &[PolyVertex], edges: &[Range<usize>]) -> bool {
    let Some((order, run_ends)) = runs(frame, points, edges, CHECKS_PER_END, None) else { return false };
    closed_runs(frame, points, edges, &order, &run_ends)
}

/// Whether each run, the edges `order[..run_ends[0]]`, then up to `run_ends[1]` and so on, ends
/// where it starts.
fn closed_runs(frame: &Frame, points: &[PolyVertex], edges: &[Range<usize>], order: &[(usize, bool)], run_ends: &[usize]) -> bool {
    let mut from = 0;
    for &to in run_ends {
        let run = order.get(from..to).unwrap_or_default();
        from = to;
        let at = |placed: Option<&(usize, bool)>| placed.and_then(|&(edge, turned)| placed_ends(points, edges, edge, turned));
        if !at(run.first()).zip(at(run.last())).is_some_and(|((start, _), (_, end))| end.near(start, frame.tol)) {
            return false;
        }
    }
    true
}

/// An edge's points and bulges as bits, the same whichever end it is listed from.
fn either_way(pts: &[PolyVertex]) -> Vec<[u64; 3]> {
    // Adding 0 makes one zero of 0 and -0.
    let bits = |p: Vec2, bulge: f64| [p.x, p.y, bulge].map(|v| (v + 0.0).to_bits());
    let bulge = |segment: Option<usize>| segment.and_then(|i| pts.get(i)).map_or(0.0, |v| v.bulge);
    let last = pts.len().saturating_sub(1);
    let ahead: Vec<_> = pts.iter().enumerate().map(|(i, v)| bits(v.p, bulge((i < last).then_some(i)))).collect();
    let back: Vec<_> = pts.iter().enumerate().rev().map(|(i, v)| bits(v.p, -bulge(i.checked_sub(1)))).collect();
    ahead.min(back)
}

/// Whether a closed run has non-degenerate geometry (a curved arc with sagitta > `tol`, or
/// vertices deviating from the chord through the farthest point by > `tol`).
/// Recognizes self-intersecting loops such as bow-ties whose signed area cancels out, while
/// rejecting zero-length point runs and collinear back-and-forth segments.
fn run_has_area(points: &[PolyVertex], edges: &[Range<usize>], placed: &[(usize, bool)], tol: f64) -> bool {
    let mut pts_out: Vec<Vec2> = Vec::new();
    for &(edge_idx, turned) in placed {
        let pts = edges.get(edge_idx).map_or(&[][..], |e| edge_points(points, e));
        let n_segs = pts.len().saturating_sub(1);
        if n_segs == 0 {
            if let Some(p) = pts.first() {
                pts_out.push(p.p);
            }
            continue;
        }
        for step in 0..n_segs {
            let (a, b, bulge) = if turned {
                let k = n_segs - 1 - step;
                (pts[k + 1].p, pts[k].p, -pts[k].bulge)
            } else {
                (pts[step].p, pts[step + 1].p, pts[step].bulge)
            };
            if bulge.is_finite() && bulge != 0.0 && 0.5 * a.dist(b) * bulge.abs() > tol {
                return true;
            }
            pts_out.push(a);
            if step + 1 == n_segs {
                pts_out.push(b);
            }
        }
    }
    let Some(&p0) = pts_out.first() else { return false };
    let Some((p1, len)) = pts_out.iter().map(|&p| (p, p0.dist(p))).max_by(|a, b| a.1.total_cmp(&b.1)) else {
        return false;
    };
    if !len.is_finite() || len <= tol {
        return false;
    }
    let dir = (p1 - p0) / len;
    pts_out.iter().any(|&p| ((p - p0).cross(dir)).abs() > tol)
}

/// Whether each edge starts where the one before it ends.
fn runs_on(points: &[PolyVertex], edges: &[Range<usize>], tol: f64) -> bool {
    edges.windows(2).all(|pair| match pair {
        [before, after] => ends(points, before).zip(ends(points, after)).is_some_and(|((_, end), (start, _))| end.near(start, tol)),
        _ => true,
    })
}

/// Ends the lookups may visit, per end of the loop. A lookup visits, in up to nine cells, the
/// ends after each cell's first unused one and before the best match so far; in a drawing that
/// is a few. A crafted loop can keep many unused ends just past the tolerance of a point it
/// returns to again and again, and visit them at every return.
const CHECKS_PER_END: usize = 32;

fn uf_find(uf: &mut [usize], mut x: usize) -> usize {
    while uf[x] != x {
        uf[x] = uf[uf[x]];
        x = uf[x];
    }
    x
}

fn uf_union(uf: &mut [usize], a: usize, b: usize) {
    let ra = uf_find(uf, a);
    let rb = uf_find(uf, b);
    if ra != rb {
        uf[rb] = ra;
    }
}

fn is_straight_two_point(pts: &[PolyVertex]) -> bool {
    pts.len() == 2 && pts[0].bulge == 0.0 && pts[1].bulge == 0.0
}

fn is_real_self_loop(pts: &[PolyVertex], tol: f64) -> bool {
    pts.first().zip(pts.last()).is_some_and(|(first, last)| {
        first.p.near(last.p, tol)
            && (pts.iter().any(|pt| !pt.p.near(first.p, tol))
                || pts.windows(2).any(|w| w[0].bulge.is_finite() && w[0].bulge != 0.0 && 0.5 * w[0].p.dist(w[1].p) * w[0].bulge.abs() > tol))
    })
}

/// Computes the graph's 2-core in `O(N)` time by peeling degree-1 vertices via a queue.
///
/// Why: peeling degree-1 vertices removes arbitrarily long or branching T-junction spurs
/// attached to closed cycles as well as short stray open leaders (`< 3` edges), while
/// preserving standalone open outlines (`>= 3` edges disconnected from the 2-core) and
/// falling back unchanged when no closed cycle exists.
fn prune_spurs(frame: &Frame, points: &[PolyVertex], edges: &[Range<usize>], checks_per_end: usize) -> Option<Vec<bool>> {
    dead_ends(frame, points, edges, checks_per_end).filter(|pruned| pruned.contains(&true))
}

/// The edges [`prune_spurs`] leaves out, all `false` when there are none; `None` when no closed
/// cycle exists or the lookups pass their budget.
fn dead_ends(frame: &Frame, points: &[PolyVertex], edges: &[Range<usize>], checks_per_end: usize) -> Option<Vec<bool>> {
    if edges.is_empty() {
        return None;
    }
    let edge_ends: Vec<Option<(Vec2, Vec2)>> = edges.iter().map(|edge| ends(points, edge).filter(|(s, e)| s.is_finite() && e.is_finite())).collect();

    let mut cells: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut rep_pos: Vec<Vec2> = Vec::new();
    let mut uf: Vec<usize> = Vec::new();
    let mut checks = (2 * edges.len()).saturating_mul(checks_per_end);

    let mut intern = |p: Vec2| -> Option<usize> {
        let cell = frame.cell(p)?;
        let mut matched: Option<usize> = None;
        let mut exact_match = false;
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(reps) = cells.get(&(cell.0 + dx, cell.1 + dy)) {
                    for &rep in reps {
                        if checks == 0 {
                            return None;
                        }
                        checks -= 1;
                        if rep_pos[rep].near(p, frame.tol) {
                            if rep_pos[rep] == p {
                                exact_match = true;
                            }
                            match matched {
                                None => matched = Some(rep),
                                Some(m) => uf_union(&mut uf, m, rep),
                            }
                        }
                    }
                }
            }
        }
        // Why: index every distinct matched endpoint position (unioned with its cluster) so
        // transitive tolerance chains A ~ B ~ C stay in one cluster regardless of insertion
        // order, while skipping bitwise-identical duplicates to keep high-degree vertices O(1).
        if let Some(m) = matched
            && exact_match
        {
            return Some(m);
        }
        let v = uf.len();
        let parent = matched.map_or(v, |m| uf_find(&mut uf, m));
        uf.push(parent);
        rep_pos.push(p);
        cells.entry(cell).or_default().push(v);
        Some(v)
    };

    let mut raw_verts: Vec<Option<(usize, usize)>> = Vec::with_capacity(edges.len());
    for end_pair in &edge_ends {
        match *end_pair {
            Some((s, e)) => raw_verts.push(Some((intern(s)?, intern(e)?))),
            None => raw_verts.push(None),
        }
    }

    let edge_verts: Vec<Option<(usize, usize)>> =
        raw_verts.into_iter().map(|pair| pair.map(|(u, v)| (uf_find(&mut uf, u), uf_find(&mut uf, v)))).collect();

    let n_verts = uf.len();
    let mut deg = vec![0usize; n_verts];
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n_verts];
    let mut in_core: Vec<bool> = vec![false; edges.len()];
    let mut collapsed: Vec<(usize, usize)> = Vec::new();
    let mut seen_straight: HashMap<(usize, usize), Vec<(Vec2, Vec2)>> = HashMap::new();
    let mut is_duplicate = vec![false; edges.len()];
    for (i, pair) in edge_verts.iter().enumerate() {
        if let Some((u, v)) = *pair {
            let pts = edge_points(points, &edges[i]);
            if u == v {
                // Why: only seed self-loops whose own endpoints meet and whose geometry extends
                // beyond `frame.tol` (e.g. a full circle); short edges bridging across a cluster
                // or tiny sub-tolerance arcs must not create a synthetic 2-core.
                if is_real_self_loop(pts, frame.tol) {
                    deg[u] += 2;
                    in_core[i] = true;
                } else {
                    collapsed.push((i, u));
                }
            } else {
                if is_straight_two_point(pts)
                    && let Some((s, e)) = edge_ends[i]
                {
                    let bucket = seen_straight.entry((u.min(v), u.max(v))).or_default();
                    for &(s0, e0) in bucket.iter() {
                        if checks == 0 {
                            return None;
                        }
                        checks -= 1;
                        if (s == s0 && e == e0) || (s == e0 && e == s0) {
                            is_duplicate[i] = true;
                            break;
                        }
                    }
                    if is_duplicate[i] {
                        continue;
                    }
                    bucket.push((s, e));
                }
                deg[u] += 1;
                deg[v] += 1;
                adj[u].push((i, v));
                adj[v].push((i, u));
                in_core[i] = true;
            }
        }
    }

    let mut queue: VecDeque<usize> = (0..n_verts).filter(|&v| deg[v] == 1).collect();
    while let Some(v) = queue.pop_front() {
        if deg[v] != 1 {
            continue;
        }
        for &(e, other) in &adj[v] {
            if in_core[e] {
                in_core[e] = false;
                deg[v] = deg[v].saturating_sub(1);
                deg[other] = deg[other].saturating_sub(1);
                if deg[other] == 1 {
                    queue.push_back(other);
                }
                break;
            }
        }
    }

    if !in_core.iter().any(|&c| c) {
        return None;
    }

    // Why: collapsed sub-tolerance edges must not seed the 2-core (or an open outline becomes a
    // synthetic cycle), but once a real 2-core survives, any collapsed edges bridging disconnected
    // core endpoints within `frame.tol` are retained while dead-end spurs are dropped.
    let collapsed_active: Vec<(usize, usize)> = collapsed.into_iter().filter(|&(_, u)| deg[u] >= 2).collect();
    if !collapsed_active.is_empty() {
        retain_collapsed_bridges(
            &CollapsedBridgeContext { frame, edge_ends: &edge_ends, edge_verts: &edge_verts, checks_per_end },
            &collapsed_active,
            &mut in_core,
        )?;
    }

    let mut comp_uf: Vec<usize> = (0..n_verts).collect();
    for pair in &edge_verts {
        if let Some((u, v)) = *pair {
            uf_union(&mut comp_uf, u, v);
        }
    }
    let mut comp_edges = vec![0usize; n_verts];
    let mut comp_has_core = vec![false; n_verts];
    for (i, pair) in edge_verts.iter().enumerate() {
        if let Some((u, _)) = *pair {
            let r = uf_find(&mut comp_uf, u);
            if !is_duplicate[i] {
                comp_edges[r] += 1;
            }
            if in_core[i] {
                comp_has_core[r] = true;
            }
        }
    }

    let mut pruned = vec![false; edges.len()];
    for (i, pair) in edge_verts.iter().enumerate() {
        match *pair {
            None => pruned[i] = true,
            Some((u, _)) => {
                let r = uf_find(&mut comp_uf, u);
                let keep = in_core[i] || (!comp_has_core[r] && comp_edges[r] >= 3);
                pruned[i] = !keep;
            }
        }
    }

    Some(pruned)
}

struct CollapsedBridgeContext<'a> {
    frame: &'a Frame,
    edge_ends: &'a [Option<(Vec2, Vec2)>],
    edge_verts: &'a [Option<(usize, usize)>],
    checks_per_end: usize,
}

/// Retains collapsed edges only where they bridge disconnected surviving core endpoints within a
/// cluster at `frame.tol`; when all core endpoints in a cluster already meet within `frame.tol`,
/// all collapsed edges there are dropped.
fn retain_collapsed_bridges(ctx: &CollapsedBridgeContext<'_>, collapsed_active: &[(usize, usize)], in_core: &mut [bool]) -> Option<()> {
    let mut by_cluster: HashMap<usize, Vec<usize>> = HashMap::new();
    for &(orig_i, cluster) in collapsed_active {
        by_cluster.entry(cluster).or_default().push(orig_i);
    }

    let mut core_pts: HashMap<usize, Vec<Vec2>> = HashMap::new();
    let mut seen: HashSet<(usize, u64, u64)> = HashSet::new();
    let bits = |v: f64| (v + 0.0).to_bits();
    for (i, &core) in in_core.iter().enumerate() {
        if !core {
            continue;
        }
        let (Some((u, v)), Some((s, e))) = (ctx.edge_verts[i], ctx.edge_ends[i]) else { continue };
        for (cluster, p) in [(u, s), (v, e)] {
            if by_cluster.contains_key(&cluster) && seen.insert((cluster, bits(p.x), bits(p.y))) {
                core_pts.entry(cluster).or_default().push(p);
            }
        }
    }

    let mut checks = (2 * collapsed_active.len() + ctx.edge_ends.len()).saturating_mul(ctx.checks_per_end);
    for (cluster, col_edges) in &by_cluster {
        let Some(pts) = core_pts.get(cluster) else { continue };
        bridge_cluster(ctx.frame, pts, col_edges, ctx.edge_ends, &mut checks, in_core)?;
    }
    Some(())
}

/// Bridges disconnected core-endpoint components in one cluster via BFS at `frame.tol`.
fn bridge_cluster(
    frame: &Frame,
    core_pts: &[Vec2],
    col_edges: &[usize],
    edge_ends: &[Option<(Vec2, Vec2)>],
    checks: &mut usize,
    in_core: &mut [bool],
) -> Option<()> {
    let k = core_pts.len();
    if k <= 1 {
        return Some(());
    }
    let mut core_uf: Vec<usize> = (0..k).collect();
    for a in 0..k {
        for b in (a + 1)..k {
            if *checks == 0 {
                return None;
            }
            *checks -= 1;
            if core_pts[a].near(core_pts[b], frame.tol) {
                uf_union(&mut core_uf, a, b);
            }
        }
    }
    let first_root = uf_find(&mut core_uf, 0);
    if (1..k).all(|i| uf_find(&mut core_uf, i) == first_root) {
        return Some(());
    }

    let mut grid: HashMap<(i64, i64), Vec<(usize, bool)>> = HashMap::new();
    for (j, &orig_i) in col_edges.iter().enumerate() {
        let Some((s, e)) = edge_ends[orig_i] else { continue };
        if let Some(c) = frame.cell(s) {
            grid.entry(c).or_default().push((j, false));
        }
        if let Some(c) = frame.cell(e) {
            grid.entry(c).or_default().push((j, true));
        }
    }

    let mut is_root = vec![false; k];
    let mut components = 0usize;
    for i in 0..k {
        let r = uf_find(&mut core_uf, i);
        if !is_root[r] {
            is_root[r] = true;
            components += 1;
        }
    }

    let mut scratch = BfsScratch { visited: vec![false; 2 * col_edges.len()], parent: vec![None; 2 * col_edges.len()], touched: Vec::new() };
    let mut searched = vec![false; k];
    let mut i = 0;
    while i < k && components > 1 {
        let r = uf_find(&mut core_uf, i);
        if searched[r] {
            i += 1;
            continue;
        }
        if bfs_bridge_from(frame, core_pts, col_edges, edge_ends, &grid, &mut core_uf, r, checks, &mut scratch, in_core)? {
            components -= 1;
        } else {
            searched[uf_find(&mut core_uf, i)] = true;
            i += 1;
        }
    }
    Some(())
}

struct BfsScratch {
    visited: Vec<bool>,
    parent: Vec<Option<usize>>,
    touched: Vec<usize>,
}

/// Runs one BFS from all core points in `start_root` across `col_edges` at `frame.tol`; returns
/// `Some(true)` when it merges `start_root` with another component and marks bridge edges.
#[allow(clippy::too_many_arguments)]
fn bfs_bridge_from(
    frame: &Frame,
    core_pts: &[Vec2],
    col_edges: &[usize],
    edge_ends: &[Option<(Vec2, Vec2)>],
    grid: &HashMap<(i64, i64), Vec<(usize, bool)>>,
    core_uf: &mut [usize],
    start_root: usize,
    checks: &mut usize,
    scratch: &mut BfsScratch,
    in_core: &mut [bool],
) -> Option<bool> {
    for h in scratch.touched.drain(..) {
        scratch.visited[h] = false;
        scratch.parent[h] = None;
    }
    let mut queue: VecDeque<(Vec2, Option<usize>)> = VecDeque::new();
    for (i, &p) in core_pts.iter().enumerate() {
        if uf_find(core_uf, i) == start_root {
            queue.push_back((p, None));
        }
    }

    while let Some((pt, prev_half)) = queue.pop_front() {
        for (t, &target) in core_pts.iter().enumerate() {
            if uf_find(core_uf, t) == start_root {
                continue;
            }
            if *checks == 0 {
                return None;
            }
            *checks -= 1;
            if pt.near(target, frame.tol) {
                let mut cur = prev_half;
                while let Some(h) = cur {
                    in_core[col_edges[h / 2]] = true;
                    cur = scratch.parent[h];
                }
                uf_union(core_uf, start_root, t);
                return Some(true);
            }
        }
        let Some(cell) = frame.cell(pt) else { continue };
        for dx in -1..=1 {
            for dy in -1..=1 {
                let Some(entries) = grid.get(&(cell.0 + dx, cell.1 + dy)) else { continue };
                for &(j, is_end) in entries {
                    let half = j * 2 + usize::from(is_end);
                    if scratch.visited[half] {
                        continue;
                    }
                    if *checks == 0 {
                        return None;
                    }
                    *checks -= 1;
                    let Some((s_j, e_j)) = edge_ends[col_edges[j]] else { continue };
                    let (entry, exit) = if is_end { (e_j, s_j) } else { (s_j, e_j) };
                    if pt.near(entry, frame.tol) {
                        scratch.visited[half] = true;
                        scratch.parent[half] = prev_half;
                        scratch.touched.push(half);
                        queue.push_back((exit, Some(half)));
                    }
                }
            }
        }
    }
    Some(false)
}

/// The edges in the order they are chained, each with whether it is turned around, and where
/// each run ends in that list. None when the lookups visit more than `checks_per_end` ends per
/// end of the loop: the loop is then read in file order.
fn runs(
    frame: &Frame,
    points: &[PolyVertex],
    edges: &[Range<usize>],
    checks_per_end: usize,
    pruned: Option<Vec<bool>>,
) -> Option<(Vec<(usize, bool)>, Vec<usize>)> {
    let mut index = EndIndex::new(frame, points, edges, checks_per_end);
    let mut used = pruned.unwrap_or_else(|| vec![false; edges.len()]);
    let (mut order, mut run_ends) = (Vec::with_capacity(edges.len()), Vec::new());
    let mut run = VecDeque::new();
    for first in 0..edges.len() {
        let Some((mut head, mut tail)) = edges.get(first).and_then(|edge| ends(points, edge)) else { continue };
        if !take(&mut used, first) {
            continue;
        }
        run.push_back((first, false));
        while let Some((edge, at_last)) = index.find(frame, tail, &used) {
            let Some((start, end)) = edges.get(edge).and_then(|e| ends(points, e)) else { break };
            if !take(&mut used, edge) {
                break;
            }
            run.push_back((edge, at_last));
            tail = if at_last { start } else { end };
        }
        while let Some((edge, at_last)) = index.find(frame, head, &used) {
            let Some((start, end)) = edges.get(edge).and_then(|e| ends(points, e)) else { break };
            if !take(&mut used, edge) {
                break;
            }
            run.push_front((edge, !at_last));
            head = if at_last { start } else { end };
        }
        if index.spent {
            return None;
        }
        order.extend(run.drain(..));
        run_ends.push(order.len());
    }
    Some((order, run_ends))
}

/// Marks an edge used; false when it already was.
fn take(used: &mut [bool], edge: usize) -> bool {
    used.get_mut(edge).is_some_and(|used| !std::mem::replace(used, true))
}

/// Where a loop's edge ends are looked up: the lower corner of the box around its finite points,
/// and the distance within which two ends meet, which is also the side of a lookup cell.
struct Frame {
    low: Vec2,
    tol: f64,
}

impl Frame {
    /// None when no point is finite, or the points span more than a double holds.
    fn of(points: &[PolyVertex]) -> Option<Frame> {
        let mut finite = points.iter().map(|v| v.p).filter(|p| p.is_finite());
        let first = finite.next()?;
        let (low, high) = finite.fold((first, first), |(low, high), p| (low.min(p), high.max(p)));
        let extent = (high.x - low.x).max(high.y - low.y);
        extent.is_finite().then(|| Frame { low, tol: (extent * MEET_SHARE).max(SAME_POINT) })
    }

    /// The cell a point is in. The box is at most a million cells across (`extent / tol`), so
    /// the conversions are exact.
    fn cell(&self, p: Vec2) -> Option<(i64, i64)> {
        p.is_finite().then(|| (((p.x - self.low.x) / self.tol).floor() as i64, ((p.y - self.low.y) / self.tol).floor() as i64))
    }
}

/// The finite edge ends of a loop, by cell. A cell is `tol` wide, so an end within `tol` of a
/// point is in the point's cell or one next to it.
struct EndIndex {
    /// Each end's cell, id (twice its edge's index, plus one for the edge's last point) and
    /// point, sorted by cell and id.
    ends: Vec<((i64, i64), usize, Vec2)>,
    /// At a cell's first entry: the cell's first entry that may still be unused.
    next: Vec<usize>,
    /// Ends lookups may still visit.
    checks: usize,
    /// The lookups visited every end they were allowed: they find nothing more.
    spent: bool,
}

impl EndIndex {
    fn new(frame: &Frame, points: &[PolyVertex], edges: &[Range<usize>], checks_per_end: usize) -> EndIndex {
        let mut ends: Vec<((i64, i64), usize, Vec2)> = edges
            .iter()
            .enumerate()
            .filter_map(|(i, edge)| ends(points, edge).map(|(start, end)| (i, start, end)))
            .flat_map(|(i, start, end)| [(2 * i, start), (2 * i + 1, end)])
            .filter_map(|(id, p)| frame.cell(p).map(|cell| (cell, id, p)))
            .collect();
        ends.sort_unstable_by_key(|&(cell, id, _)| (cell, id));
        let next = (0..ends.len()).collect();
        let checks = ends.len().saturating_mul(checks_per_end);
        EndIndex { ends, next, checks, spent: false }
    }

    /// The unused edge listed first with an end within `tol` of `p`, and whether that end is the
    /// edge's last point (its first point when both are).
    fn find(&mut self, frame: &Frame, p: Vec2, used: &[bool]) -> Option<(usize, bool)> {
        let (x, y) = frame.cell(p)?;
        let mut best = None;
        for cell in (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (x + dx, y + dy))) {
            best = self.first_within(cell, p, frame.tol, used, best).or(best);
        }
        best.map(|id| (id / 2, id % 2 == 1))
    }

    /// The first end in `cell` within `tol` of `p` whose edge is unused, listed before `below`.
    /// Used ends at the front of the cell are skipped once for good.
    fn first_within(&mut self, cell: (i64, i64), p: Vec2, tol: f64, used: &[bool], below: Option<usize>) -> Option<usize> {
        let unused = |id: usize| !used.get(id / 2).copied().unwrap_or(true);
        let first = self.ends.partition_point(|(c, ..)| *c < cell);
        let mut at = self.next.get(first).copied()?;
        while self.ends.get(at).is_some_and(|&(c, id, _)| c == cell && !unused(id)) {
            at += 1;
        }
        if let Some(next) = self.next.get_mut(first) {
            *next = at;
        }
        for &(c, id, q) in self.ends.get(at..).unwrap_or_default() {
            if c != cell || below.is_some_and(|below| id >= below) {
                break;
            }
            if self.checks == 0 {
                self.spent = true;
                return None;
            }
            self.checks -= 1;
            if unused(id) && q.near(p, tol) {
                return Some(id);
            }
        }
        None
    }
}

fn edge_points<'a>(points: &'a [PolyVertex], edge: &Range<usize>) -> &'a [PolyVertex] {
    points.get(edge.clone()).unwrap_or_default()
}

/// An edge's first and last point.
fn ends(points: &[PolyVertex], edge: &Range<usize>) -> Option<(Vec2, Vec2)> {
    let points = edge_points(points, edge);
    Some((points.first()?.p, points.last()?.p))
}

/// An edge's first and last point as placed, turned around or not.
fn placed_ends(points: &[PolyVertex], edges: &[Range<usize>], edge: usize, turned: bool) -> Option<(Vec2, Vec2)> {
    let (start, end) = ends(points, edges.get(edge)?)?;
    Some(if turned { (end, start) } else { (start, end) })
}

/// Appends an edge's vertices. Turned around, its points come in reverse order, and each arc's
/// bulge is negated and moved to the vertex that now starts the arc.
fn append(out: &mut Vec<PolyVertex>, edge: &[PolyVertex], turned: bool) {
    if turned {
        let before = edge.iter().rev().skip(1).map(Some).chain([None]);
        extend(out, edge.iter().rev().zip(before).map(|(v, before)| PolyVertex::with_bulge(v.p, before.map_or(0.0, |b| -b.bulge))));
    } else {
        extend(out, edge.iter().copied());
    }
}

/// Appends vertices, leaving out the first when the list already ends there; its bulge then goes
/// on the list's last vertex.
fn extend(out: &mut Vec<PolyVertex>, mut vertices: impl Iterator<Item = PolyVertex>) {
    if let Some(first) = vertices.next() {
        match out.last_mut() {
            Some(last) if last.p.near(first.p, SAME_POINT) => last.bulge = first.bulge,
            _ => out.push(first),
        }
    }
    out.extend(vertices);
}
