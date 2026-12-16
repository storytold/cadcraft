//! Joining the edges of a HATCH edge path into loops.
//!
//! The DXF Reference lists a boundary path's edges one after another: group 72 gives each edge's
//! type, and the edge's own groups follow. Some files list the edges out of order, or store some
//! of them end to start. Read in file order, the vertex list of such a path jumps from edge to
//! edge, and the even-odd fill then fills the polygon those jumps make instead of the outline.

use std::collections::{HashMap, VecDeque};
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
    let mut out = Vec::with_capacity(points.len().saturating_add(edges.len()));
    let chained = Frame::of(points).and_then(|frame| {
        if runs_on(points, edges, frame.tol) {
            let is_closed = edges
                .first()
                .and_then(|e| ends(points, e))
                .zip(edges.last().and_then(|e| ends(points, e)))
                .is_some_and(|((start, _), (_, end))| end.near(start, frame.tol));
            if is_closed {
                return None;
            }
            let pruned = prune_spurs(&frame, points, edges, CHECKS_PER_END)?;
            return runs(&frame, points, edges, CHECKS_PER_END, Some(pruned)).map(|r| (frame, r));
        }
        let unpruned = runs(&frame, points, edges, CHECKS_PER_END, None)?;
        let result = prune_spurs(&frame, points, edges, CHECKS_PER_END)
            .and_then(|pruned| runs(&frame, points, edges, CHECKS_PER_END, Some(pruned)))
            .unwrap_or(unpruned);
        Some((frame, result))
    });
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

/// Signed area of a circular arc chord+bulge segment, positive when CCW.
fn arc_segment_area(chord: f64, bulge: f64) -> f64 {
    if !bulge.is_finite() || bulge == 0.0 || chord <= 0.0 {
        return 0.0;
    }
    if bulge.abs() < 1e-4 {
        return (chord * chord * bulge) / 3.0;
    }
    let ak = bulge.abs();
    let r = chord * (1.0 + ak * ak) / (4.0 * ak);
    let theta = 4.0 * ak.atan();
    bulge.signum() * 0.5 * r * r * (theta - theta.sin())
}

/// Whether a closed run encloses a non-degenerate area larger than `tol * tol`.
fn run_has_area(points: &[PolyVertex], edges: &[Range<usize>], placed: &[(usize, bool)], tol: f64) -> bool {
    let Some((origin, _)) = placed.first().and_then(|&(edge, turned)| placed_ends(points, edges, edge, turned)) else {
        return false;
    };
    let mut area = 0.0_f64;
    let mut prev: Option<Vec2> = None;
    for &(edge_idx, turned) in placed {
        let pts = edges.get(edge_idx).map_or(&[][..], |e| edge_points(points, e));
        let n_segs = pts.len().saturating_sub(1);
        for step in 0..n_segs {
            let (a, b, bulge) = if turned {
                let k = n_segs - 1 - step;
                (pts[k + 1].p, pts[k].p, -pts[k].bulge)
            } else {
                (pts[step].p, pts[step + 1].p, pts[step].bulge)
            };
            if let Some(p) = prev
                && p != a
            {
                area += 0.5 * (p - origin).cross(a - origin);
            }
            area += 0.5 * (a - origin).cross(b - origin) + arc_segment_area(a.dist(b), bulge);
            prev = Some(b);
        }
    }
    area.is_finite() && area.abs() > tol * tol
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
                        if (s.near(s0, frame.tol) && e.near(e0, frame.tol)) || (s.near(e0, frame.tol) && e.near(s0, frame.tol)) {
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
    // synthetic cycle), but once a real 2-core survives, a fine-scale peel on collapsed edges at
    // surviving core vertices retains corner bridges while peeling micro-step spurs.
    let collapsed_active: Vec<(usize, usize)> = collapsed.into_iter().filter(|&(_, u)| deg[u] >= 2).collect();
    if !collapsed_active.is_empty() {
        retain_collapsed_bridges(
            &CollapsedBridgeContext { frame, points, edges, edge_ends: &edge_ends, edge_verts: &edge_verts, checks_per_end, n_verts },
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

    pruned.iter().any(|&p| p).then_some(pruned)
}

struct CollapsedBridgeContext<'a> {
    frame: &'a Frame,
    points: &'a [PolyVertex],
    edges: &'a [Range<usize>],
    edge_ends: &'a [Option<(Vec2, Vec2)>],
    edge_verts: &'a [Option<(usize, usize)>],
    checks_per_end: usize,
    n_verts: usize,
}

struct FineGraph {
    fine_tol: f64,
    low: Vec2,
    checks: usize,
    cells: HashMap<(i64, i64), Vec<usize>>,
    coarse_to_fine: HashMap<(i64, i64), Vec<usize>>,
    pos: Vec<Vec2>,
    cluster: Vec<usize>,
    uf: Vec<usize>,
}

impl FineGraph {
    fn new(frame: &Frame, collapsed_len: usize, total_edges: usize, checks_per_end: usize) -> Self {
        Self {
            fine_tol: (frame.tol * 1e-3).max(1e-12),
            low: frame.low,
            checks: (2 * collapsed_len + total_edges).saturating_mul(checks_per_end),
            cells: HashMap::new(),
            coarse_to_fine: HashMap::new(),
            pos: Vec::new(),
            cluster: Vec::new(),
            uf: Vec::new(),
        }
    }

    fn cell(&self, p: Vec2) -> Option<(i64, i64)> {
        p.is_finite().then(|| (((p.x - self.low.x) / self.fine_tol).floor() as i64, ((p.y - self.low.y) / self.fine_tol).floor() as i64))
    }

    fn intern(&mut self, frame: &Frame, p: Vec2, cluster: usize) -> Option<usize> {
        let fcell = self.cell(p)?;
        let ccell = frame.cell(p)?;
        let mut matched: Option<usize> = None;
        let mut exact_match = false;
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(reps) = self.cells.get(&(fcell.0 + dx, fcell.1 + dy)) {
                    for &rep in reps {
                        if self.checks == 0 {
                            return None;
                        }
                        self.checks -= 1;
                        if self.cluster[rep] == cluster && self.pos[rep].near(p, self.fine_tol) {
                            if self.pos[rep] == p {
                                exact_match = true;
                            }
                            match matched {
                                None => matched = Some(rep),
                                Some(m) => uf_union(&mut self.uf, m, rep),
                            }
                        }
                    }
                }
            }
        }
        if let Some(m) = matched
            && exact_match
        {
            return Some(m);
        }
        let v = self.uf.len();
        let parent = matched.map_or(v, |m| uf_find(&mut self.uf, m));
        self.uf.push(parent);
        self.pos.push(p);
        self.cluster.push(cluster);
        self.cells.entry(fcell).or_default().push(v);
        self.coarse_to_fine.entry(ccell).or_default().push(v);
        Some(v)
    }

    fn pin_endpoint(&mut self, frame: &Frame, p: Vec2, cluster: usize, pinned: &mut [bool]) -> Option<()> {
        let fcell = self.cell(p)?;
        let mut matched_fine = false;
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(reps) = self.cells.get(&(fcell.0 + dx, fcell.1 + dy)) {
                    for &rep in reps {
                        if self.checks == 0 {
                            return None;
                        }
                        self.checks -= 1;
                        if self.cluster[rep] == cluster && self.pos[rep].near(p, self.fine_tol) {
                            let r = uf_find(&mut self.uf, rep);
                            pinned[r] = true;
                            matched_fine = true;
                        }
                    }
                }
            }
        }
        if matched_fine {
            return Some(());
        }
        let ccell = frame.cell(p)?;
        let mut best: Option<(f64, usize)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(reps) = self.coarse_to_fine.get(&(ccell.0 + dx, ccell.1 + dy)) {
                    for &rep in reps {
                        if self.checks == 0 {
                            return None;
                        }
                        self.checks -= 1;
                        if self.cluster[rep] == cluster && self.pos[rep].near(p, frame.tol) {
                            let d = self.pos[rep].dist(p);
                            if best.is_none_or(|(bd, _)| d < bd) {
                                best = Some((d, rep));
                            }
                        }
                    }
                }
            }
        }
        if let Some((_, best_rep)) = best {
            let r = uf_find(&mut self.uf, best_rep);
            pinned[r] = true;
        }
        Some(())
    }
}

/// Runs an `O(|collapsed|)` fine-scale peel on collapsed edges attached to surviving core vertices,
/// pinning fine vertices touched by surviving core edges so corner bridges stay and micro-spurs peel.
fn retain_collapsed_bridges(ctx: &CollapsedBridgeContext<'_>, collapsed_active: &[(usize, usize)], in_core: &mut [bool]) -> Option<()> {
    let mut fg = FineGraph::new(ctx.frame, collapsed_active.len(), ctx.edges.len(), ctx.checks_per_end);
    let mut has_collapsed = vec![false; ctx.n_verts];
    for &(_, u) in collapsed_active {
        has_collapsed[u] = true;
    }

    let mut raw_fine: Vec<(usize, usize, usize)> = Vec::with_capacity(collapsed_active.len());
    for &(orig_i, cluster) in collapsed_active {
        let Some((s, e)) = ctx.edge_ends[orig_i] else { continue };
        let fs = fg.intern(ctx.frame, s, cluster)?;
        let fe = fg.intern(ctx.frame, e, cluster)?;
        raw_fine.push((orig_i, fs, fe));
    }

    let n_fine = fg.uf.len();
    let mut fdeg = vec![0usize; n_fine];
    let mut fadj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n_fine];
    let mut fine_edges: Vec<(usize, usize, usize)> = Vec::new();
    let mut fine_in_core: Vec<bool> = Vec::new();
    let mut fine_collapsed: Vec<(usize, usize)> = Vec::new();
    let mut fine_seen_straight: HashMap<(usize, usize), Vec<(Vec2, Vec2)>> = HashMap::new();

    for (orig_i, raw_u, raw_v) in raw_fine {
        let fu = uf_find(&mut fg.uf, raw_u);
        let fv = uf_find(&mut fg.uf, raw_v);
        if fu == fv {
            fine_collapsed.push((orig_i, fu));
            continue;
        }
        if is_straight_two_point(edge_points(ctx.points, &ctx.edges[orig_i]))
            && let Some((s, e)) = ctx.edge_ends[orig_i]
        {
            let bucket = fine_seen_straight.entry((fu.min(fv), fu.max(fv))).or_default();
            let mut dup = false;
            for &(s0, e0) in bucket.iter() {
                if fg.checks == 0 {
                    return None;
                }
                fg.checks -= 1;
                if (s.near(s0, fg.fine_tol) && e.near(e0, fg.fine_tol)) || (s.near(e0, fg.fine_tol) && e.near(s0, fg.fine_tol)) {
                    dup = true;
                    break;
                }
            }
            if dup {
                continue;
            }
            bucket.push((s, e));
        }
        let fe = fine_edges.len();
        fdeg[fu] += 1;
        fdeg[fv] += 1;
        fadj[fu].push((fe, fv));
        fadj[fv].push((fe, fu));
        fine_edges.push((orig_i, fu, fv));
        fine_in_core.push(true);
    }

    let mut pinned = vec![false; n_fine];
    for (i, &core) in in_core.iter().enumerate() {
        if !core {
            continue;
        }
        let (Some((u, v)), Some((s, e))) = (ctx.edge_verts[i], ctx.edge_ends[i]) else { continue };
        for (cluster, p) in [(u, s), (v, e)] {
            if has_collapsed[cluster] {
                fg.pin_endpoint(ctx.frame, p, cluster, &mut pinned)?;
            }
        }
    }

    let mut fqueue: VecDeque<usize> = (0..n_fine).filter(|&v| !pinned[v] && fdeg[v] == 1).collect();
    while let Some(v) = fqueue.pop_front() {
        if pinned[v] || fdeg[v] != 1 {
            continue;
        }
        for &(fe, other) in &fadj[v] {
            if fine_in_core[fe] {
                fine_in_core[fe] = false;
                fdeg[v] = fdeg[v].saturating_sub(1);
                fdeg[other] = fdeg[other].saturating_sub(1);
                if !pinned[other] && fdeg[other] == 1 {
                    fqueue.push_back(other);
                }
                break;
            }
        }
    }

    for (k, &(orig_i, _, _)) in fine_edges.iter().enumerate() {
        if fine_in_core[k] {
            in_core[orig_i] = true;
        }
    }
    for (orig_i, fu) in fine_collapsed {
        let r = uf_find(&mut fg.uf, fu);
        if pinned[r] || fdeg[r] >= 2 {
            in_core[orig_i] = true;
        }
    }
    Some(())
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
