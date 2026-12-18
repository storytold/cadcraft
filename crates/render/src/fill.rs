//! Polygon filling: even-odd regions to triangles (slab decomposition), wide polylines.

use cadcraft_doc::LwPolyline;
use cadcraft_geom::{Bounds2, MAX_TESSELLATED_POINTS, Polyline, Segment, Vec2};

use crate::pen::MITER_LIMIT;

/// Triangulate an even-odd region bounded by closed loops (holes allowed) by cutting it into
/// horizontal slabs at every vertex y and emitting trapezoids. Two edges that cross inside a slab
/// (a bowtie, two loops crossing each other) swap order there, so such a slab is cut again at the
/// crossing and each part is paired on its own. Robust for any input; output size is
/// O(slabs × crossings), capped for hostile inputs: past `MAX_FILL_EDGES` edges nothing is
/// filled, and once the triangles pass `MAX_FILL_POINTS` points the slabs above are left out.
/// `triangulate_evenodd_whole` says when that happened.
pub fn triangulate_evenodd(loops: &[Vec<Vec2>]) -> Vec<Vec2> {
    triangulate_within(loops, MAX_FILL_POINTS, Rule::EvenOdd).0
}

/// [`triangulate_evenodd`], and whether its triangles cover the whole region (false when a cap
/// left part of it out). A display list drawn from triangles that don't is marked truncated, so a
/// fill left part-done is never silent (#3636).
pub(crate) fn triangulate_evenodd_whole(loops: &[Vec<Vec2>]) -> (Vec<Vec2>, bool) {
    triangulate_within(loops, MAX_FILL_POINTS, Rule::EvenOdd)
}

/// [`triangulate_evenodd_whole`] for the non-zero region: what any loop winds around, so loops
/// that overlap (wound the same way) fill their union, with no edges inside it.
pub(crate) fn triangulate_nonzero_whole(loops: &[Vec<Vec2>]) -> (Vec<Vec2>, bool) {
    triangulate_within(loops, MAX_FILL_POINTS, Rule::NonZero)
}

/// Which parts of the plane a set of loops fills.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// Points inside an odd number of loops.
    EvenOdd,
    /// Points the loops wind around (their winding numbers add to other than 0).
    NonZero,
}

/// Most edges a region may have to be filled at all (hostile inputs).
const MAX_FILL_EDGES: usize = 200_000;

/// Points past which a region's triangles stop (hostile inputs): the slab that passes it is the
/// last one filled.
const MAX_FILL_POINTS: usize = 6_000_000;

/// Active-edge visits across all slabs past which triangulation stops and returns `whole = false`
/// (hostile inputs whose overlapping edges collapse under non-zero winding without growing `out`).
const MAX_FILL_VISITS: usize = 4_000_000;

/// [`triangulate_evenodd_whole`] with the triangles stopping once they pass `max` points.
#[cfg(test)]
fn triangulate_evenodd_within(loops: &[Vec<Vec2>], max: usize) -> (Vec<Vec2>, bool) {
    triangulate_within(loops, max, Rule::EvenOdd)
}

/// An edge ordered bottom to top with its winding direction (+1 up, -1 down).
type Edge = ((Vec2, Vec2), i32);

type Item = (usize, Bounds2, Vec<Edge>);

/// Shared slab-decomposition state across disjoint loop groups of one region.
struct SlabState {
    /// Slabs created by cutting at crossings, per group of loops (separated groups do not share
    /// crossings, so one allowance for the whole region would run out on many small copies of a
    /// shape); past this the group's remaining crossings are left unsplit rather than letting a
    /// hostile input run away. Every cut costs at least one visit, so `visits` bounds the total.
    cuts_left: usize,
    /// Active-edge visits across all slabs.
    visits: usize,
    max: usize,
    rule: Rule,
    close: f64,
}

/// The region of `loops` by `rule`, with the triangles stopping once they pass `max` points.
/// Groups of loops whose bounding boxes are separated (by a vertical or a horizontal gap,
/// recursively) cannot affect each other's parity or winding, so each group is cut on its own:
/// disjoint outlines do not multiply each other's slabs.
fn triangulate_within(loops: &[Vec<Vec2>], max: usize, rule: Rule) -> (Vec<Vec2>, bool) {
    // (original index, bounds, edges) per loop.
    let mut items: Vec<Item> = Vec::new();
    let mut total = 0usize;
    let mut far = 0.0f64;
    for (k, l) in loops.iter().enumerate() {
        let n = l.len();
        if n < 3 {
            continue;
        }
        let mut edges: Vec<Edge> = Vec::new();
        for i in 0..n {
            let (Some(&a), Some(&b)) = (l.get(i), l.get((i + 1) % n)) else { continue };
            if (a.y - b.y).abs() > 1e-15 && a.is_finite() && b.is_finite() {
                far = far.max(a.x.abs()).max(a.y.abs()).max(b.x.abs()).max(b.y.abs());
                edges.push(if a.y < b.y { ((a, b), 1) } else { ((b, a), -1) });
            }
        }
        total += edges.len();
        if total > MAX_FILL_EDGES {
            return (Vec::new(), false);
        }
        if !edges.is_empty() {
            let bounds = Bounds2::from_points(edges.iter().flat_map(|((a, b), _)| [*a, *b]));
            items.push((k, bounds, edges));
        }
    }
    if items.is_empty() {
        return (Vec::new(), true);
    }
    let close = if rule == Rule::NonZero { nonzero_close(loops, far) } else { 0.0 };
    let mut out = Vec::new();
    let mut state = SlabState { cuts_left: MAX_CROSSING_CUTS, visits: 0, max, rule, close };
    // Loop visits all the partitioning may make: an input that peels one loop off a big group at a
    // time would rescan the rest each time, so past this a group is cut as it stands (as before partitioning existed).
    let mut split_work = 64 * items.len() + 4_000_000;
    let mut stack = vec![items];
    while let Some(mut group) = stack.pop() {
        if group.is_empty() {
            continue;
        }
        let parts = match split_work.checked_sub(2 * group.len()) {
            Some(rest) => {
                split_work = rest;
                let parts = split_groups(&mut group, true);
                if parts.len() > 1 { parts } else { split_groups(&mut group, false) }
            }
            None => Vec::new(),
        };
        if parts.len() > 1 {
            // Lowest-first when popped.
            stack.extend(parts.into_iter().rev());
            continue;
        }
        group.sort_by_key(|g| g.0);
        let edges: Vec<Edge> = group.into_iter().flat_map(|g| g.2).collect();
        state.cuts_left = MAX_CROSSING_CUTS;
        if slabs(edges, &mut out, &mut state) {
            return (out, false);
        }
    }
    (out, true)
}

/// `group` cut into the chains of loops whose extents along x (or y) overlap, in order along it;
/// one chain when nothing separates them (then `group` is left as it was, but for its order).
fn split_groups(group: &mut Vec<Item>, along_x: bool) -> Vec<Vec<Item>> {
    let span = |b: &Bounds2| if along_x { (b.min.x, b.max.x) } else { (b.min.y, b.max.y) };
    group.sort_by(|a, b| span(&a.1).0.total_cmp(&span(&b.1).0));
    let mut parts: Vec<Vec<Item>> = Vec::new();
    let mut reach = f64::NEG_INFINITY;
    for item in std::mem::take(group) {
        match parts.last_mut() {
            Some(part) if span(&item.1).0 <= reach => {
                reach = reach.max(span(&item.1).1);
                part.push(item);
            }
            _ => {
                reach = span(&item.1).1;
                parts.push(vec![item]);
            }
        }
    }
    if parts.len() == 1 {
        *group = parts.pop().unwrap_or_default();
    }
    parts
}

/// The slab decomposition of `edges` appended to `out`; true when it stopped at a budget cap.
fn slabs(mut edges: Vec<Edge>, out: &mut Vec<Vec2>, state: &mut SlabState) -> bool {
    let mut ys: Vec<f64> = edges.iter().flat_map(|((a, b), _)| [a.y, b.y]).collect();
    ys.sort_by(f64::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    edges.sort_by(|a, b| a.0.0.y.total_cmp(&b.0.0.y));
    let mut active: Vec<Edge> = Vec::new();
    let mut next = 0usize;
    let mut pending: Vec<(f64, f64)> = Vec::new();
    for w in ys.windows(2) {
        let (Some(&y0), Some(&y1)) = (w.first(), w.get(1)) else { continue };
        let ym = (y0 + y1) / 2.0;
        while let Some(e) = edges.get(next) {
            if e.0.0.y <= ym {
                active.push(*e);
                next += 1;
            } else {
                break;
            }
        }
        active.retain(|e| e.0.1.y > ym);
        pending.clear();
        pending.push((y0, y1));
        while let Some((ya, yb)) = pending.pop() {
            state.visits = state.visits.saturating_add(active.len().max(1));
            if state.visits > MAX_FILL_VISITS {
                return true;
            }
            let ymid = (ya + yb) / 2.0;
            let mut xs: Vec<(f64, f64, f64, i32)> = active.iter().map(|(e, w)| (x_at(e, ymid), x_at(e, ya), x_at(e, yb), *w)).collect();
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            if state.cuts_left > 0 {
                let mut cuts: Vec<f64> = Vec::new();
                for pair in xs.windows(2) {
                    let (Some(l), Some(r)) = (pair.first(), pair.get(1)) else { continue };
                    if let Some(y) = crossing_y(l, r, ya, yb) {
                        cuts.push(y);
                    }
                }
                if !cuts.is_empty() {
                    cuts.sort_by(f64::total_cmp);
                    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
                    cuts.truncate(state.cuts_left);
                    state.cuts_left -= cuts.len();
                    // Push the parts top-down so the lowest is processed first.
                    let mut top = yb;
                    for &c in cuts.iter().rev() {
                        pending.push((c, top));
                        top = c;
                    }
                    pending.push((ya, top));
                    continue;
                }
            }
            // Past the cap the slabs from this one up are left out. It is checked before a slab
            // that adds triangles rather than after the one that passed it, so the triangles are
            // the same and a region whose last slab passes it is whole.
            if xs.len() >= 2 && out.len() > state.max {
                return true;
            }
            let mut trapezoid = |l: &(f64, f64, f64, i32), r: &(f64, f64, f64, i32)| {
                let (a, b, c, d) = (Vec2::new(l.1, ya), Vec2::new(r.1, ya), Vec2::new(r.2, yb), Vec2::new(l.2, yb));
                out.extend_from_slice(&[a, b, c, a, c, d]);
            };
            match state.rule {
                Rule::EvenOdd => {
                    for pair in xs.chunks(2) {
                        if let [l, r] = pair {
                            trapezoid(l, r);
                        }
                    }
                }
                // From where the winding leaves 0 to where it comes back, as one trapezoid. Edges
                // that meet across the whole slab (within `close`: two pieces' edges on one line,
                // from different end points) count as one place, so pieces that only touch there
                // leave no gap between them.
                Rule::NonZero => {
                    let mut wind = 0;
                    let mut from = None;
                    let mut i = 0;
                    while let Some(first) = xs.get(i) {
                        let mut last = first;
                        let before = wind;
                        while let Some(x) = xs.get(i) {
                            if (x.1 - first.1).abs() > state.close || (x.2 - first.2).abs() > state.close {
                                break;
                            }
                            wind += x.3;
                            last = x;
                            i += 1;
                        }
                        if before == 0 && wind != 0 {
                            from = Some(*first);
                        } else if before != 0
                            && wind == 0
                            && let Some(l) = from.take()
                        {
                            trapezoid(&l, last);
                        }
                    }
                }
            }
        }
    }
    false
}

/// How near two edges' ends at a slab's bottom and top are for the non-zero rule to take them as
/// one: a billionth of the thickest loop's local width (`4 * area / perimeter`, which stays near a
/// band's width however long or rotated it is, unlike the region's largest extent), plus 64 ULPs
/// of the largest coordinate magnitude so touching pieces far from the origin still meet.
fn nonzero_close(loops: &[Vec<Vec2>], far: f64) -> f64 {
    let mut local = 0.0f64;
    for l in loops {
        let Some(&origin) = l.first().filter(|p| p.is_finite()) else { continue };
        let n = l.len();
        if n < 3 {
            continue;
        }
        let mut area2 = 0.0f64;
        let mut perim = 0.0f64;
        for i in 0..n {
            let (Some(&a), Some(&b)) = (l.get(i), l.get((i + 1) % n)) else { continue };
            if a.is_finite() && b.is_finite() {
                area2 += (a - origin).cross(b - origin);
                perim += a.dist(b);
            }
        }
        if perim > 0.0 {
            local = local.max(2.0 * area2.abs() / perim);
        }
    }
    local * 1e-9 + far * 64.0 * f64::EPSILON
}

/// How many extra slab boundaries crossings may add over one region.
const MAX_CROSSING_CUTS: usize = 100_000;

fn x_at(e: &(Vec2, Vec2), y: f64) -> f64 {
    let t = (y - e.0.y) / (e.1.y - e.0.y);
    e.0.x + (e.1.x - e.0.x) * t
}

/// Where two edges ordered `l` before `r` at the slab's middle swap sides, if that happens
/// strictly inside the slab. Each entry is (x at the middle, x at `ya`, x at `yb`).
fn crossing_y(l: &(f64, f64, f64, i32), r: &(f64, f64, f64, i32), ya: f64, yb: f64) -> Option<f64> {
    let (da, db) = (l.1 - r.1, l.2 - r.2);
    // Ordered at the middle, so a swap shows as `l` right of `r` at one boundary.
    if da <= 0.0 && db <= 0.0 {
        return None;
    }
    // The gap is linear in y: it is zero at this fraction of the way from ya to yb.
    let t = da / (da - db);
    if !t.is_finite() {
        return None;
    }
    let y = ya + (yb - ya) * t;
    (y > ya && y < yb && y - ya > 1e-12 && yb - y > 1e-12).then_some(y)
}

/// The points of `seg` (both ends included) into `pts`, spending `budget` as
/// [`Polyline::tessellate_within`] does: once it is spent the segment is its chord. Every arc of a
/// wide polyline samples up to thousands of points and makes six triangle corners from each, so a
/// polyline of many tiny-tolerance arcs would otherwise build gigabytes (#1922).
pub(crate) fn sample_within(seg: &Segment, tol: f64, budget: &mut usize, pts: &mut Vec<Vec2>) {
    if *budget > 0 {
        let from = pts.len();
        seg.tessellate(tol, pts);
        *budget = budget.saturating_sub(pts.len().saturating_sub(from));
    } else {
        pts.extend([seg.start(), seg.end()]);
    }
}

/// Triangles for a polyline with widths (constant or tapered per segment), sampling at most
/// about [`MAX_TESSELLATED_POINTS`] points as the centre line does.
pub fn wide_polyline(p: &LwPolyline, tol: f64) -> Vec<Vec2> {
    let mut budget = MAX_TESSELLATED_POINTS;
    wide_polyline_within(p, tol, &mut budget)
}

/// [`wide_polyline`] spending `budget` sampled points.
fn wide_polyline_within(p: &LwPolyline, tol: f64, budget: &mut usize) -> Vec<Vec2> {
    let pl = Polyline { vertices: p.vertices.clone(), closed: p.closed };
    let mut out = Vec::new();
    let mut ends: Vec<(BandEnd, BandEnd)> = Vec::new();
    let n = p.vertices.len();
    for (i, seg) in pl.segments().iter().enumerate() {
        let v = p.vertices.get(i % n.max(1)).copied().unwrap_or_default();
        let (w0, w1) = if p.const_width > 0.0 { (p.const_width, p.const_width) } else { (v.start_width, v.end_width) };
        let mut pts = Vec::new();
        sample_within(seg, tol, budget, &mut pts);
        let m = pts.len();
        if m < 2 {
            continue;
        }
        let mut edges = Vec::with_capacity(m);
        for (k, q) in pts.iter().enumerate() {
            let t = k as f64 / (m - 1) as f64;
            let w = (w0 + (w1 - w0) * t) / 2.0;
            let dir = if k + 1 < m { pts.get(k + 1).map(|n| *n - *q) } else { pts.get(k.wrapping_sub(1)).map(|pv| *q - *pv) }
                .unwrap_or(Vec2::X)
                .normalized();
            let nrm = dir.perp() * w;
            let cur = (*q + nrm, *q - nrm);
            if let Some(&(a, b)) = edges.last() {
                out.extend_from_slice(&[a, b, cur.1, a, cur.1, cur.0]);
            }
            edges.push(cur);
        }
        // A segment of no length (a repeated vertex) has no direction to join along: the
        // segments on either side of it meet at the same point and join each other.
        let end = |c: usize, inner: usize, w: f64| {
            let (centre, toward) = (*pts.get(c)?, *pts.get(inner)?);
            (centre.dist(toward) > cadcraft_geom::EPS).then_some(())?;
            Some(BandEnd { centre, toward, edge: *edges.get(c)?, inner_edge: *edges.get(inner)?, hw: w / 2.0 })
        };
        if let (Some(start), Some(finish)) = (end(0, 1, w0), end(m - 1, m - 2, w1)) {
            ends.push((start, finish));
        }
    }
    // The corner at each vertex where one segment's band ends and the next one's starts.
    for pair in ends.windows(2) {
        if let [(_, arriving), (leaving, _)] = pair {
            corner(&mut out, arriving, leaving);
        }
    }
    if p.closed
        && ends.len() > 1
        && let (Some(last), Some(first)) = (ends.last(), ends.first())
    {
        corner(&mut out, &last.1, &first.0);
    }
    out
}

/// One end of a segment's band: its centre point and the sample next to it inside the segment,
/// with the band's edge points (left, right of the centre line) at both.
struct BandEnd {
    centre: Vec2,
    toward: Vec2,
    edge: (Vec2, Vec2),
    inner_edge: (Vec2, Vec2),
    hw: f64,
}

/// Fill the corner between the band arriving at `a` and the one leaving from `b`: their outer
/// edges are extended until they meet (a miter), or joined straight across (a bevel) when they
/// would meet further out than [`MITER_LIMIT`] half widths. Each edge keeps its own direction,
/// so tapered segments meet where their edges do.
fn corner(out: &mut Vec<Vec2>, a: &BandEnd, b: &BandEnd) {
    let c = a.centre;
    let (d0, d1) = ((a.centre - a.toward).normalized(), (b.toward - b.centre).normalized());
    let scale = a.hw.max(b.hw);
    let turn = d0.cross(d1);
    if scale <= 0.0 || turn.abs() <= 1e-12 {
        return; // no width, or straight on (or straight back)
    }
    // The outer side of the turn: right of a left turn, left of a right turn.
    let pick = |e: (Vec2, Vec2)| if turn > 0.0 { e.1 } else { e.0 };
    let (a0, a1, b0, b1) = (pick(a.inner_edge), pick(a.edge), pick(b.edge), pick(b.inner_edge));
    let miter = cadcraft_geom::line_line_infinite(a0, a1, b1, b0)
        .filter(|&(tip, t, u)| t >= 1.0 - 1e-9 && u >= 1.0 - 1e-9 && tip.dist(c) <= MITER_LIMIT * scale);
    match miter {
        Some((tip, ..)) => out.extend_from_slice(&[c, a1, tip, c, tip, b0]),
        None => out.extend_from_slice(&[c, a1, b0]),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn area(tris: &[Vec2]) -> f64 {
        tris.chunks(3).map(|t| ((t[1] - t[0]).cross(t[2] - t[0]) / 2.0).abs()).sum()
    }

    #[test]
    fn square_with_hole() {
        let outer = vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)];
        let hole = vec![Vec2::new(4.0, 4.0), Vec2::new(6.0, 4.0), Vec2::new(6.0, 6.0), Vec2::new(4.0, 6.0)];
        let t = triangulate_evenodd(&[outer, hole]);
        assert!((area(&t) - 96.0).abs() < 1e-9);
    }

    #[test]
    fn nonzero_fills_the_union_of_overlapping_loops() {
        let sq = |x: f64, y: f64| vec![Vec2::new(x, y), Vec2::new(x + 4.0, y), Vec2::new(x + 4.0, y + 4.0), Vec2::new(x, y + 4.0)];
        // Two 4x4 squares overlapping in a 2x2 square: even-odd leaves the overlap out, non-zero
        // fills it once.
        let loops = [sq(0.0, 0.0), sq(2.0, 2.0)];
        assert!((area(&triangulate_evenodd(&loops)) - 24.0).abs() < 1e-9);
        let (t, whole) = triangulate_nonzero_whole(&loops);
        assert!(whole && (area(&t) - 28.0).abs() < 1e-9, "{}", area(&t));
    }

    #[test]
    fn nonzero_stops_past_the_visit_budget_and_says_so() {
        // 4,000 stacked vertical rectangles on x in [-0.5, 0.5] spanning overlapping y ranges:
        // their non-zero union emits only one trapezoid per slab (well under MAX_FILL_POINTS),
        // but visits ~16M active edges without MAX_FILL_VISITS.
        let loops: Vec<Vec<Vec2>> = (0..4_000)
            .map(|k| {
                let y0 = f64::from(k);
                let y1 = 10_000.0 + f64::from(k);
                vec![Vec2::new(-0.5, y0), Vec2::new(0.5, y0), Vec2::new(0.5, y1), Vec2::new(-0.5, y1)]
            })
            .collect();
        let (_, whole) = triangulate_nonzero_whole(&loops);
        assert!(!whole, "work cap stops overlapping bands and reports incomplete");
    }

    #[test]
    fn disjoint_outlines_do_not_multiply_each_others_slabs() {
        let n = 1_000;
        let loops: Vec<Vec<Vec2>> = (0..n)
            .map(|i| {
                let (x, jitter) = (i as f64 * 3.0, i as f64 * 0.001);
                vec![Vec2::new(x, jitter), Vec2::new(x + 2.0, jitter), Vec2::new(x + 2.0, 2.0 + jitter), Vec2::new(x, 2.0 + jitter)]
            })
            .collect();
        let t = triangulate_evenodd(&loops);
        assert!((area(&t) - 4.0 * n as f64).abs() < 1e-6);
        // Two triangles per square: no slab was cut at another square's height.
        assert_eq!(t.len(), 6 * n);
    }

    /// Many separated copies of a self-crossing loop each get their own crossing cuts: the copies
    /// together need more cuts than one group's allowance, and none of them is left unsplit.
    #[test]
    fn separated_copies_each_cut_their_own_crossings() {
        let star = [(0.0, 5.0), (3.0, -4.0), (-5.0, 2.0), (5.0, 1.0), (-3.0, -5.0)];
        let copy = |dx: f64| star.iter().map(|&(x, y)| Vec2::new(x + dx, y)).collect::<Vec<_>>();
        let (one, whole) = triangulate_evenodd_whole(&[copy(0.0)]);
        assert!(whole && area(&one) > 0.0);
        let n = 20_000;
        let loops: Vec<Vec<Vec2>> = (0..n).map(|i| copy(20.0 * f64::from(i))).collect();
        let (t, whole) = triangulate_evenodd_whole(&loops);
        let expected = area(&one) * f64::from(n);
        assert!(whole && (area(&t) - expected).abs() < 1e-6 * expected, "{} vs {expected}", area(&t));
    }

    /// Rectangles that peel off one at a time along alternating axes (each split isolates a single loop
    /// from a large group) still triangulate correctly, with the partition work bounded.
    #[test]
    fn alternating_peeling_is_bounded_and_correct() {
        let m = 1_000;
        let (mf, mut loops) = (m as f64, Vec::new());
        let rect = |x0: f64, x1: f64, y0: f64, y1: f64| vec![Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)];
        for i in 0..m {
            let i = i as f64;
            loops.push(rect(2.0 * i, 2.0 * i + 1.0, 2.0 * i, 2.0 * mf));
            loops.push(rect(2.0 * i + 2.0, 2.0 * mf + 1.0, 2.0 * i, 2.0 * i + 1.0));
        }
        let expected: f64 = (0..m).map(|i| (2.0 * mf - 2.0 * i as f64) + (2.0 * mf - 2.0 * i as f64 - 1.0)).sum();
        let t = triangulate_evenodd(&loops);
        assert!((area(&t) - expected).abs() < 1e-6 * expected, "{} vs {expected}", area(&t));
    }

    #[test]
    fn triangle_area() {
        let t = triangulate_evenodd(&[vec![Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(0.0, 3.0)]]);
        assert!((area(&t) - 6.0).abs() < 1e-9);
    }

    /// How many of the triangles contain `p` (points on an edge are avoided by the callers).
    fn cover(tris: &[Vec2], p: Vec2) -> usize {
        tris.chunks(3)
            .filter(|t| {
                let s = |a: Vec2, b: Vec2| (b - a).cross(p - a);
                let (u, v, w) = (s(t[0], t[1]), s(t[1], t[2]), s(t[2], t[0]));
                (u >= 0.0 && v >= 0.0 && w >= 0.0) || (u <= 0.0 && v <= 0.0 && w <= 0.0)
            })
            .count()
    }

    /// Even-odd parity of `p` against the loops, as an oracle independent of the triangulation.
    fn inside(loops: &[Vec<Vec2>], p: Vec2) -> bool {
        let mut crossings = 0;
        for l in loops {
            for i in 0..l.len() {
                let (a, b) = (l[i], l[(i + 1) % l.len()]);
                if (a.y > p.y) != (b.y > p.y) {
                    let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
                    if x > p.x {
                        crossings += 1;
                    }
                }
            }
        }
        crossings % 2 == 1
    }

    /// Every sample point off the edges is covered exactly once when the oracle says inside and
    /// never when it says outside.
    fn assert_matches_oracle(loops: &[Vec<Vec2>], lo: f64, hi: f64) {
        let t = triangulate_evenodd(loops);
        let n = 23;
        for i in 0..n {
            for j in 0..n {
                // Irrational-ish offsets keep the samples off every vertex, edge and crossing.
                let p = Vec2::new(lo + (hi - lo) * (i as f64 + 0.3137) / n as f64, lo + (hi - lo) * (j as f64 + 0.6180) / n as f64);
                let want = usize::from(inside(loops, p));
                assert_eq!(cover(&t, p), want, "coverage at {p:?}");
            }
        }
    }

    #[test]
    fn bowtie_crossing_inside_a_slab() {
        // The crossing at (1, 1) lies strictly inside the only slab, y in [0, 2].
        let bowtie = vec![Vec2::new(0.0, 0.0), Vec2::new(2.0, 2.0), Vec2::new(2.0, 0.0), Vec2::new(0.0, 2.0)];
        let t = triangulate_evenodd(std::slice::from_ref(&bowtie));
        assert!((area(&t) - 2.0).abs() < 1e-9, "two lobes of area 1, got {}", area(&t));
        assert_matches_oracle(&[bowtie], -0.5, 2.5);
    }

    #[test]
    fn bowtie_off_centre_crossing() {
        // Crossing at y = 1.2, not at the slab's middle, so the middle ordering alone is wrong too.
        let bowtie = vec![Vec2::new(0.0, 0.0), Vec2::new(3.0, 3.0), Vec2::new(3.0, 0.0), Vec2::new(0.0, 2.0)];
        assert_matches_oracle(&[bowtie], -0.5, 3.5);
    }

    #[test]
    fn two_loops_crossing_each_other() {
        // Two squares overlapping: even-odd leaves the overlap empty; their crossings sit inside
        // the slabs between the vertex rows.
        let a = vec![Vec2::new(0.0, 0.0), Vec2::new(4.0, 1.0), Vec2::new(3.0, 5.0), Vec2::new(-1.0, 4.0)];
        let b = vec![Vec2::new(2.0, 2.0), Vec2::new(6.0, 3.0), Vec2::new(5.0, 7.0), Vec2::new(1.0, 6.0)];
        let t = triangulate_evenodd(&[a.clone(), b.clone()]);
        // Each parallelogram has area 17; even-odd drops the overlap twice. The overlap is
        // sampled on a grid, so compare loosely; the oracle below is the exact check.
        assert!((area(&t) - (2.0 * 17.0 - 2.0 * overlap_area(&a, &b))).abs() < 0.3, "area {}", area(&t));
        assert_matches_oracle(&[a, b], -1.5, 7.5);
    }

    /// Area where both loops are inside, sampled on a fine grid; good to a few hundredths.
    fn overlap_area(a: &[Vec2], b: &[Vec2]) -> f64 {
        let (la, lb) = (vec![a.to_vec()], vec![b.to_vec()]);
        let n = 400;
        let (lo, hi) = (-2.0, 8.0);
        let cell = (hi - lo) / n as f64;
        let mut both = 0usize;
        for i in 0..n {
            for j in 0..n {
                let p = Vec2::new(lo + (i as f64 + 0.5) * cell, lo + (j as f64 + 0.5) * cell);
                if inside(&la, p) && inside(&lb, p) {
                    both += 1;
                }
            }
        }
        both as f64 * cell * cell
    }

    #[test]
    fn simple_loops_still_match_the_oracle() {
        let outer = vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)];
        let hole = vec![Vec2::new(4.0, 4.0), Vec2::new(6.0, 4.0), Vec2::new(6.0, 6.0), Vec2::new(4.0, 6.0)];
        assert_matches_oracle(&[outer.clone(), hole.clone()], -1.0, 11.0);
        let reversed: Vec<Vec2> = outer.iter().rev().copied().collect();
        assert_matches_oracle(&[reversed, hole], -1.0, 11.0);
        let tri = vec![Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(0.0, 3.0)];
        assert_matches_oracle(&[tri], -1.0, 5.0);
    }

    /// A wide polyline of 100 half circles at a tiny tolerance: each could sample 4,096 points.
    pub(crate) fn arcs() -> LwPolyline {
        let vertices = (0..100)
            .map(|i| cadcraft_geom::PolyVertex { bulge: 1.0, ..cadcraft_geom::PolyVertex::new(Vec2::new(f64::from(i) * 100.0, 0.0)) })
            .collect();
        LwPolyline { vertices, closed: false, const_width: 1.0, elevation: 0.0, plinegen: false }
    }

    /// Sampling stops at the budget, past which each arc is a chord (#1922). The budget is checked
    /// before each segment, so the last one sampled may pass it by up to 4,096 points; each point
    /// makes six triangle corners.
    #[test]
    fn wide_arcs_stop_sampling_at_the_budget() {
        let mut budget = 1000;
        let tris = wide_polyline_within(&arcs(), 1e-9, &mut budget);
        assert!(!tris.is_empty() && tris.len() <= 6 * (1000 + 4096 + 2 * 100), "{}", tris.len());
    }

    fn wide(points: &[(f64, f64)], closed: bool, width: f64) -> LwPolyline {
        let vertices = points.iter().map(|&(x, y)| cadcraft_geom::PolyVertex::new(Vec2::new(x, y))).collect();
        LwPolyline { vertices, closed, const_width: width, elevation: 0.0, plinegen: false }
    }

    /// Two segments of a wide polyline meet in a mitred corner: the outer corner of the bend is
    /// filled, not left as a notch between the two segments (#3443).
    #[test]
    fn wide_polyline_corners_are_mitred() {
        let tris = wide_polyline(&wide(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], false, 2.0), 0.01);
        assert!(cover(&tris, Vec2::new(10.9, -0.9)) > 0);
        // A closed polyline's corner at its first vertex is mitred too.
        let tris = wide_polyline(&wide(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)], true, 2.0), 0.01);
        assert!(cover(&tris, Vec2::new(-0.9, -0.9)) > 0);
        // A repeated vertex (common in imported drawings) doesn't stop the corner.
        let tris = wide_polyline(&wide(&[(0.0, 0.0), (10.0, 0.0), (10.0, 0.0), (10.0, 10.0)], false, 2.0), 0.01);
        assert!(cover(&tris, Vec2::new(10.9, -0.9)) > 0);
    }

    /// A tapered segment meets the next one along its own edges, not along an offset of its
    /// centre line: a segment widening from 2 to 4 meets one 2 wide where their edges meet.
    #[test]
    fn tapered_corners_follow_the_segment_edges() {
        let mut p = wide(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], false, 0.0);
        for (v, (w0, w1)) in p.vertices.iter_mut().zip([(2.0, 4.0), (2.0, 2.0)]) {
            (v.start_width, v.end_width) = (w0, w1);
        }
        let tris = wide_polyline(&p, 0.01);
        // The first segment's outer edge runs from (0, -1) to (10, -2), so it meets the second's
        // (x = 11) at (11, -2.1); an offset of the centre line would stop at (11, -2).
        assert!(cover(&tris, Vec2::new(10.95, -2.05)) > 0);
        assert!(cover(&tris, Vec2::new(11.05, -2.05)) == 0);
    }

    /// A corner sharper than the miter limit is bevelled instead of growing a long spike out past
    /// the vertex.
    #[test]
    fn sharp_corners_are_bevelled() {
        let tris = wide_polyline(&wide(&[(0.0, 0.0), (10.0, 0.0), (0.0, 0.5)], false, 2.0), 0.01);
        let reach = tris.iter().map(|p| p.x).fold(f64::MIN, f64::max);
        assert!(reach < 10.0 + MITER_LIMIT, "{reach}");
    }

    /// Straight on, no corner is added: the band covers each point once, so a translucent
    /// polyline doesn't darken where its segments meet.
    #[test]
    fn straight_runs_add_no_corner() {
        let tris = wide_polyline(&wide(&[(0.0, 0.0), (5.0, 0.0), (10.0, 0.0)], false, 2.0), 0.01);
        assert!((area(&tris) - 20.0).abs() < 1e-9, "{}", area(&tris));
    }

    /// The star polygon {n/((n-1)/2)} for an odd `n`: `n` points on a circle of radius 1000, each
    /// joined to the one almost opposite, so its edges cross each other many times (#3636).
    pub(crate) fn star(n: usize) -> Vec<Vec2> {
        let step = (n - 1) / 2;
        (0..n).map(|i| Vec2::polar(Vec2::ZERO, 1000.0, std::f64::consts::TAU * ((i * step) % n) as f64 / n as f64 + 0.1234567)).collect()
    }

    /// Past its cap a fill stops after the slab that passed it, and says so: its triangles are then
    /// the start of the whole fill. A fill whose last slab passes the cap leaves nothing out, even
    /// under a sliver too thin to make a slab of its own (#3636).
    #[test]
    fn filling_stops_past_its_cap_and_says_so() {
        let loops = [star(21)];
        let (all, whole) = triangulate_evenodd_within(&loops, usize::MAX);
        assert!(whole && all.len() > 1000, "{}", all.len());
        assert_eq!(triangulate_evenodd_whole(&loops), (all.clone(), true));
        assert_eq!(triangulate_evenodd(&loops), all);
        let (cut, whole) = triangulate_evenodd_within(&loops, all.len() / 2);
        assert!(!whole && cut.len() > all.len() / 2 && cut.len() < all.len() && all.starts_with(&cut), "{} of {}", cut.len(), all.len());
        assert_eq!(triangulate_evenodd_within(&loops, all.len() - 1), (all, true));
        let square = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)];
        let sliver = vec![Vec2::new(0.0, 5.0), Vec2::new(1.0, 5.0 + 1e-13), Vec2::new(2.0, 5.0)];
        let (tris, whole) = triangulate_evenodd_within(&[square, sliver], 5);
        assert!(whole && tris.len() == 6, "{tris:?}");
    }

    /// A region with more edges than [`MAX_FILL_EDGES`] is not filled at all, and says so.
    #[test]
    fn a_region_with_too_many_edges_is_left_empty_and_says_so() {
        let ring = |n: usize| -> Vec<Vec2> {
            (0..n).map(|i| Vec2::polar(Vec2::ZERO, 1000.0, std::f64::consts::TAU * i as f64 / n as f64 + 0.1234567)).collect()
        };
        let (tris, whole) = triangulate_evenodd_whole(&[ring(MAX_FILL_EDGES)]);
        assert!(whole && !tris.is_empty());
        assert_eq!(triangulate_evenodd_whole(&[ring(MAX_FILL_EDGES + 1)]), (Vec::new(), false));
        // No edges at all is an empty region, not a cut one.
        assert_eq!(triangulate_evenodd_whole(&[vec![Vec2::ZERO, Vec2::X]]), (Vec::new(), true));
    }

    #[test]
    fn degenerate_input() {
        assert!(triangulate_evenodd(&[vec![Vec2::ZERO, Vec2::X]]).is_empty());
        // NaN input must not panic; the result itself is unspecified.
        let _ = triangulate_evenodd(&[vec![Vec2::new(f64::NAN, 0.0), Vec2::X, Vec2::Y]]);
    }
}
