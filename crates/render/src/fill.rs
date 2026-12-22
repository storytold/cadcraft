//! Polygon filling: even-odd regions to triangles (slab decomposition), wide polylines.

use cadcraft_doc::LwPolyline;
use cadcraft_geom::{MAX_TESSELLATED_POINTS, Polyline, Segment, Vec2};

use crate::pen::MITER_LIMIT;
use crate::work::WorkBudget;

/// Triangulate an even-odd region bounded by closed loops (holes allowed) by cutting it into
/// horizontal slabs at every vertex y and pairing the edges that cross each slab. Two edges that
/// cross inside a slab (a bowtie, two loops crossing each other) swap order there, so such a slab
/// is cut again at the crossing and each part is paired on its own. A pair of edges bounds one
/// trapezoid over all the slabs in a row it pairs in, so the output grows with how often the
/// pairing changes (at vertices and crossings) rather than with slabs × edges (#3636). A region
/// whose passes visit many more edges than its trapezoids make points goes on slab by slab
/// (`CARRY`). Robust for any input, with hostile inputs bounded in output and in work: past
/// `MAX_FILL_EDGES` edges nothing is filled, and once the triangles pass `MAX_FILL_POINTS`
/// points, or the passes over the slabs would visit more than `MAX_FILL_VISITS` edges, the
/// slabs above are left out.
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

/// Points past which a region's triangles stop (hostile inputs), counting those of the
/// trapezoids still open: the slab that passes it is the last one filled.
const MAX_FILL_POINTS: usize = 6_000_000;

/// Edges the passes over an even-odd region's slabs may visit (hostile inputs). Each pass, over a slab or a
/// part of one cut at crossings, builds and sorts the edges across it; carried trapezoids add no
/// points, so the point cap does not bound these passes while they are carried. A little over
/// what the 501-point star needs (52,957,630 visits), the most of the fills measured for #3636;
/// past it a region stops within seconds rather than visiting slabs × edges. Regions whose passes
/// make few points can still reach it: those carried within the [`Carry`] budget throughout, and
/// those whose crossings cut their slabs into many passes.
const MAX_FILL_VISITS: usize = 1 << 26;

/// How long a region's trapezoids are carried from slab to slab: while its passes have visited no
/// more than `floor` edges plus `per_point` for each point its triangles have made so far. Past
/// that the trapezoids still open end, and the slabs from there up are filled one by one, each
/// pair emitted on its own as before trapezoids were carried: points then grow with the edges
/// visited, so the point cap stops a hostile region about where it did then. Carrying saves points
/// where the pairing holds over many slabs, but every pass still visits every edge across its
/// slab: n thin rectangles staggered in height keep their pairs over 2n - 1 slabs, 2n² visits for
/// 6n points. Trapezoids still open earn nothing: keeping them open costs no points, so rectangles
/// sharing their bottom, all opened in the first slab, would otherwise be visited to the work
/// bound.
#[derive(Clone, Copy)]
struct Carry {
    floor: usize,
    per_point: usize,
}

/// The carry budget fills run with. The floor covers a fill's first passes, made before it has
/// made many points. Measured with it, the most visits per point made a whole star needs at any
/// height: 49 for the 501-point star, 96 for it 10^9 from the origin, 94 for the 121-point star
/// scaled to radii up to 10^15; 128 keeps them whole. 100,000 rectangles staggered in height stop
/// at the point cap after 2,266,530 visits and 100,000 sharing their bottom after 2,399,868,
/// against 2,003,640 and 2,399,868 filled slab by slab from the start and the 2^26 of the work
/// bound with trapezoids carried throughout. Stars scaled to radii of 10^9 and more, whose
/// crossings cut their slabs into many more passes, may need more (about 225 for the 251-point
/// star) and go on slab by slab.
const CARRY: Carry = Carry { floor: 1 << 18, per_point: 128 };

/// Active-edge visits across all slabs past which a non-zero fill stops and returns `whole = false`
/// (hostile inputs whose overlapping edges collapse under non-zero winding without growing `out`).
/// Non-zero fills go slab by slab and are not carried, so [`MAX_FILL_VISITS`] and [`CARRY`] are
/// for even-odd fills only.
const MAX_NONZERO_VISITS: usize = 4_000_000;

/// [`triangulate_evenodd_whole`] with the triangles stopping once they pass `max` points.
#[cfg(test)]
fn triangulate_evenodd_within(loops: &[Vec<Vec2>], max: usize) -> (Vec<Vec2>, bool) {
    triangulate_within(loops, max, Rule::EvenOdd)
}

/// The same triangulation as [`triangulate_evenodd`], charged to `budget` before every scan,
/// allocation and write it makes. `None` once the work or the output cap is spent, or when a cap
/// would leave part of the region out: a caller then refuses the whole region rather than using a
/// partial triangulation.
pub(crate) fn triangulate_evenodd_bounded(loops: &[Vec<Vec2>], budget: &mut WorkBudget) -> Option<Vec<Vec2>> {
    let (tris, whole, _) = fill_slabs_budgeted(loops, Rule::EvenOdd, MAX_FILL_POINTS, MAX_CROSSING_CUTS, MAX_FILL_VISITS, CARRY, Some(budget))?;
    whole.then_some(tris)
}

/// Charge `units` to the optional budget; an unbounded call (the renderer's fill) never spends.
fn spend(budget: &mut Option<&mut WorkBudget>, units: usize) -> bool {
    match budget {
        Some(b) => b.spend(units),
        None => true,
    }
}

/// Charge `verts` vertices appended to a list that will then hold `len`, against the optional
/// budget; false when a bounded call is spent or would pass its output cap.
fn keep(budget: &mut Option<&mut WorkBudget>, len: usize, verts: usize) -> bool {
    match budget {
        Some(b) => b.keep(len, verts),
        None => true,
    }
}

/// Comparisons a sort of `n` items is charged (at most `n × ceil(log2 n)`); shared with the
/// bounded clip probes, which hold a crossing buffer to the same charge.
pub(crate) fn sort_cost(n: usize) -> usize {
    n.saturating_mul(usize::BITS.saturating_sub(n.leading_zeros()) as usize)
}

/// The region of `loops` by `rule`, with the triangles stopping once they pass `max` points.
fn triangulate_within(loops: &[Vec<Vec2>], max: usize, rule: Rule) -> (Vec<Vec2>, bool) {
    let visits = match rule {
        Rule::EvenOdd => MAX_FILL_VISITS,
        Rule::NonZero => MAX_NONZERO_VISITS,
    };
    let (tris, whole, _) = fill_slabs(loops, rule, max, MAX_CROSSING_CUTS, visits, CARRY);
    (tris, whole)
}

/// [`triangulate_within`] cutting slabs at no more than `cuts` crossings in all, carrying the
/// trapezoids of an even-odd fill while `carry` allows, and stopping before a pass that would take
/// the edges visited past `visits`. Also gives the edges its passes visited.
fn fill_slabs(loops: &[Vec<Vec2>], rule: Rule, max: usize, cuts: usize, visits: usize, carry: Carry) -> (Vec<Vec2>, bool, usize) {
    fill_slabs_budgeted(loops, rule, max, cuts, visits, carry, None).unwrap_or((Vec::new(), false, 0))
}

/// Build and sort the fill's oriented edges and slab boundaries, charging the optional budget.
fn prepare_fill_edges(loops: &[Vec<Vec2>], budget: &mut Option<&mut WorkBudget>) -> Option<(Vec<(Vec2, Vec2)>, Vec<i32>, Vec<f64>)> {
    // Each edge bottom to top, with +1 when its loop runs up it and -1 when down.
    let mut edges: Vec<(Vec2, Vec2)> = Vec::new();
    let mut winds: Vec<i32> = Vec::new();
    for l in loops {
        let n = l.len();
        if n < 3 {
            continue;
        }
        if !spend(budget, n) {
            return None;
        }
        for i in 0..n {
            let (Some(&a), Some(&b)) = (l.get(i), l.get((i + 1) % n)) else { continue };
            if (a.y - b.y).abs() > 1e-15 && a.is_finite() && b.is_finite() {
                if !keep(budget, edges.len().saturating_add(1), 2) {
                    return None;
                }
                edges.push(if a.y < b.y { (a, b) } else { (b, a) });
                winds.push(if a.y < b.y { 1 } else { -1 });
            }
        }
    }
    if edges.is_empty() || edges.len() > MAX_FILL_EDGES {
        return Some((edges, winds, Vec::new()));
    }
    let ys_len = edges.len().saturating_mul(2);
    if !keep(budget, ys_len, ys_len.saturating_add(sort_cost(ys_len))) {
        return None;
    }
    let mut ys: Vec<f64> = edges.iter().flat_map(|(a, b)| [a.y, b.y]).collect();
    ys.sort_by(f64::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    let mut sorted: Vec<((Vec2, Vec2), i32)> = edges.into_iter().zip(winds).collect();
    if !spend(budget, sort_cost(sorted.len())) {
        return None;
    }
    sorted.sort_by(|a, b| a.0.0.y.total_cmp(&b.0.0.y));
    let (edges, winds): (Vec<(Vec2, Vec2)>, Vec<i32>) = sorted.into_iter().unzip();
    Some((edges, winds, ys))
}

/// Cut a slab at its crossings, pushing the parts top-down so the lowest is processed first.
/// Returns whether the slab was cut and pushed; `None` when the budget refuses the work.
fn push_fill_cuts(
    xs: &[Cross],
    ya: f64,
    yb: f64,
    cuts_left: &mut usize,
    pending: &mut Vec<(f64, f64)>,
    budget: &mut Option<&mut WorkBudget>,
) -> Option<bool> {
    if !spend(budget, xs.len()) {
        return None;
    }
    let mut cuts: Vec<f64> = Vec::new();
    for pair in xs.windows(2) {
        let (Some(l), Some(r)) = (pair.first(), pair.get(1)) else { continue };
        if let Some(y) = crossing_y_tol(l, r, ya, yb) {
            if !keep(budget, cuts.len().saturating_add(1), 1) {
                return None;
            }
            cuts.push(y);
        }
    }
    if cuts.is_empty() {
        return Some(false);
    }
    if !spend(budget, sort_cost(cuts.len())) {
        return None;
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    cuts.truncate(*cuts_left);
    *cuts_left -= cuts.len();
    let mut top = yb;
    for &c in cuts.iter().rev() {
        if !keep(budget, pending.len().saturating_add(1), 1) {
            return None;
        }
        pending.push((c, top));
        top = c;
    }
    if !keep(budget, pending.len().saturating_add(1), 1) {
        return None;
    }
    pending.push((ya, top));
    Some(true)
}

fn fill_slabs_budgeted(
    loops: &[Vec<Vec2>],
    rule: Rule,
    max: usize,
    cuts: usize,
    visits: usize,
    carry: Carry,
    mut budget: Option<&mut WorkBudget>,
) -> Option<(Vec<Vec2>, bool, usize)> {
    let (edges, winds, ys) = prepare_fill_edges(loops, &mut budget)?;
    if edges.is_empty() {
        return Some((Vec::new(), true, 0));
    }
    if edges.len() > MAX_FILL_EDGES {
        return Some((Vec::new(), false, 0));
    }
    let close = nonzero_close(loops, &edges);
    let mut out = Vec::new();
    Runs::check_new(edges.len(), &mut budget)?;
    let mut runs = Runs::new(edges.len());
    // The edges crossing the current slab, as indices into `edges`.
    let mut active: Vec<usize> = Vec::new();
    let mut next = 0usize;
    // Slabs created by cutting at crossings, over the whole region; past this the remaining
    // crossings are left unsplit rather than letting a hostile input run away.
    let mut cuts_left = cuts;
    // Edges visited by the passes so far. A window's retain goes over the edges of the pass before
    // it, counted there, and over each edge once more as it comes in.
    let mut visited = 0usize;
    // A non-zero fill's trapezoids run between edges that need not be next to each other in a
    // slab, so they are not carried: it goes slab by slab from the start.
    let mut carrying = rule == Rule::EvenOdd;
    let mut pending: Vec<(f64, f64)> = Vec::new();
    for w in ys.windows(2) {
        let (Some(&y0), Some(&y1)) = (w.first(), w.get(1)) else { continue };
        if !spend(&mut budget, 1) {
            return None;
        }
        let ym = (y0 + y1) / 2.0;
        while let Some(e) = edges.get(next) {
            if e.0.y <= ym {
                if !keep(&mut budget, active.len().saturating_add(1), 1) {
                    return None;
                }
                active.push(next);
                next += 1;
            } else {
                break;
            }
        }
        if !spend(&mut budget, active.len()) {
            return None;
        }
        active.retain(|&i| edges.get(i).is_some_and(|e| e.1.y > ym));
        pending.clear();
        if !keep(&mut budget, pending.len().saturating_add(1), 1) {
            return None;
        }
        pending.push((y0, y1));
        while let Some((ya, yb)) = pending.pop() {
            // Past the work bound the slabs from this one up are left out, as past the cap. It is
            // counted before a pass, whether the pass cuts the slab at crossings or pairs it.
            // A non-zero fill also counts a pass over no edges, as #3809 does.
            visited = visited.saturating_add(match rule {
                Rule::EvenOdd => active.len(),
                Rule::NonZero => active.len().max(1),
            });
            if visited > visits {
                runs.finish(&mut out, &edges, &mut budget)?;
                return Some((out, false, visited));
            }
            // Past the carry budget the trapezoids still open end below this slab, and the slabs
            // from here up are filled one by one.
            if carrying && visited > carry.per_point.saturating_mul(out.len()).saturating_add(carry.floor) {
                runs.finish(&mut out, &edges, &mut budget)?;
                carrying = false;
            }
            if !keep(&mut budget, active.len(), sort_cost(active.len())) {
                return None;
            }
            let ymid = (ya + yb) / 2.0;
            let mut xs: Vec<Cross> = active.iter().filter_map(|&i| edges.get(i).map(|e| (x_at(e, ymid), x_at(e, ya), x_at(e, yb), i))).collect();
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            if cuts_left > 0 && push_fill_cuts(&xs, ya, yb, &mut cuts_left, &mut pending, &mut budget)? {
                continue;
            }
            // Past the cap the slabs from this one up are left out: the trapezoids still open
            // end below it. It is checked before a slab that adds triangles, counting the points
            // the open trapezoids will add, so a region that fits in it is filled whole.
            if xs.len() >= 2 && out.len().saturating_add(runs.points()) > max {
                runs.finish(&mut out, &edges, &mut budget)?;
                return Some((out, false, visited));
            }
            match rule {
                Rule::EvenOdd if carrying => runs.slab(&mut out, &edges, &xs, ya, yb, &mut budget)?,
                Rule::EvenOdd => {
                    for [l, r] in xs.as_chunks::<2>().0 {
                        trapezoid(&mut out, l, r, ya, yb, &mut budget)?;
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
                            if (x.1 - first.1).abs() > close || (x.2 - first.2).abs() > close {
                                break;
                            }
                            wind += winds.get(x.3).copied().unwrap_or(0);
                            last = x;
                            i += 1;
                        }
                        if before == 0 && wind != 0 {
                            from = Some(*first);
                        } else if before != 0
                            && wind == 0
                            && let Some(l) = from.take()
                        {
                            trapezoid(&mut out, &l, last, ya, yb, &mut budget)?;
                        }
                    }
                }
            }
        }
    }
    runs.finish(&mut out, &edges, &mut budget)?;
    Some((out, true, visited))
}

/// One filled slab and the original sides it follows.
pub(crate) struct Slab {
    pub corners: [Vec2; 4],
    pub sides: [(Vec2, Vec2); 2],
}

/// Image masks keep raw vertices, including closely spaced ones. Use the renderer's slab
/// calculation without its fill simplifications, and refuse incomplete work. Non-finite raw
/// paths are rejected by the CPU mask, rather than repaired by dropping vertices.
pub(crate) fn image_slabs(outline: &[Vec2], budget: &mut WorkBudget) -> Option<Vec<Slab>> {
    if !budget.spend(outline.len()) {
        return None;
    }
    if !crate::clip_outline_is_finite(outline) {
        return Some(Vec::new());
    }
    if !budget.spend(outline.len().saturating_mul(2)) {
        return None;
    }
    if crate::image_region::no_area(outline)? {
        return Some(Vec::new());
    }
    if !budget.keep(outline.len(), outline.len()) {
        return None;
    }
    let loops = [outline.to_vec()];
    let mut slabs = Vec::new();
    let budget = Some(budget);
    let (_, whole) = raw_triangulate(&loops, Some(&mut slabs), budget)?;
    whole.then_some(slabs)
}

type RawEdge = ((Vec2, Vec2), i32);
type Crossing = (f64, f64, f64, i32);

fn raw_active_edges(
    edges: &[RawEdge],
    next: &mut usize,
    active: &mut Vec<RawEdge>,
    (y0, y1): (f64, f64),
    budget: &mut Option<&mut WorkBudget>,
) -> Option<()> {
    while let Some(e) = edges.get(*next) {
        if e.0.0.y > y0 {
            break;
        }
        if !keep(budget, active.len().saturating_add(1), 1) {
            return None;
        }
        active.push(*e);
        *next += 1;
    }
    if !spend(budget, active.len()) {
        return None;
    }
    active.retain(|e| e.0.1.y >= y1);
    Some(())
}

fn raw_slab_boundaries(edges: &[RawEdge], budget: &mut Option<&mut WorkBudget>) -> Option<Vec<f64>> {
    let ys_len = edges.len().saturating_mul(2);
    if !keep(budget, ys_len, ys_len.saturating_add(sort_cost(ys_len)).saturating_add(ys_len)) || !spend(budget, sort_cost(edges.len())) {
        return None;
    }
    let mut ys: Vec<f64> = edges.iter().flat_map(|((a, b), _)| [a.y, b.y]).collect();
    ys.sort_by(f64::total_cmp);
    ys.dedup_by(|a, b| *a == *b);
    Some(ys)
}

fn raw_triangulate(loops: &[Vec<Vec2>], mut slabs: Option<&mut Vec<Slab>>, mut budget: Option<&mut WorkBudget>) -> Option<(Vec<Vec2>, bool)> {
    let mut edges = raw_fill_edges(loops, &mut budget)?;
    if edges.is_empty() {
        return Some((Vec::new(), true));
    }
    if edges.len() > MAX_FILL_EDGES {
        return Some((Vec::new(), false));
    }
    let ys = raw_slab_boundaries(&edges, &mut budget)?;
    edges.sort_by(|a, b| a.0.0.y.total_cmp(&b.0.0.y));
    let out: Vec<Vec2> = Vec::new();
    let mut active: Vec<RawEdge> = Vec::new();
    let mut next = 0usize;
    let mut cuts_left = MAX_CROSSING_CUTS;
    let mut pending: Vec<(f64, f64)> = Vec::new();
    let mut crossings: Vec<RawCrossing> = Vec::new();
    for w in ys.windows(2) {
        let (Some(&y0), Some(&y1)) = (w.first(), w.get(1)) else { continue };
        if !spend(&mut budget, 1) {
            return None;
        }
        raw_active_edges(&edges, &mut next, &mut active, (y0, y1), &mut budget)?;
        if !keep(&mut budget, 1, 1) {
            return None;
        }
        pending.clear();
        crossings.clear();
        pending.push((y0, y1));
        while let Some((ya, yb)) = pending.pop() {
            if !spend(&mut budget, 1) {
                return None;
            }
            if !spend(&mut budget, active.len()) {
                return None;
            }
            let xs = slab_crossings(&active, ya, yb, &crossings, &mut budget)?;
            if cuts_left > 0 {
                if !keep(&mut budget, xs.len(), xs.len()) {
                    return None;
                }
                let mut cuts: Vec<f64> = Vec::new();
                for pair in xs.windows(2) {
                    let (Some(l), Some(r)) = (pair.first(), pair.get(1)) else { continue };
                    if let Some(y) = crossing_y(l, r, ya, yb, true) {
                        if !retain_raw_crossing([l, r], &active, (ya, yb), y, &mut crossings, &mut budget)? {
                            continue;
                        }
                        cuts.push(y);
                    }
                }
                if !cuts.is_empty() {
                    if !spend(&mut budget, sort_cost(cuts.len())) {
                        return None;
                    }
                    cuts.sort_by(f64::total_cmp);
                    cuts.dedup_by(|a, b| *a == *b);
                    if cuts.len() > cuts_left {
                        return None;
                    }
                    cuts_left -= cuts.len();
                    // Push the parts top-down so the lowest is processed first.
                    let mut top = yb;
                    for &c in cuts.iter().rev() {
                        if !keep(&mut budget, pending.len().saturating_add(1), 1) {
                            return None;
                        }
                        pending.push((c, top));
                        top = c;
                    }
                    if !keep(&mut budget, pending.len().saturating_add(1), 1) {
                        return None;
                    }
                    pending.push((ya, top));
                    continue;
                }
            }
            if cuts_left == 0 && !spend(&mut budget, xs.len()) {
                return None;
            }
            if cuts_left == 0 && xs.windows(2).any(|w| w.first().zip(w.get(1)).is_some_and(|(l, r)| crossing_y(l, r, ya, yb, true).is_some())) {
                return None;
            }
            if xs.len() >= 2 && out.len() > MAX_FILL_POINTS {
                return Some((out, false));
            }
            let mut emit = |l: &Crossing, r: &Crossing| -> Option<()> {
                let (a, b, c, d) = (Vec2::new(l.1, ya), Vec2::new(r.1, ya), Vec2::new(r.2, yb), Vec2::new(l.2, yb));
                if let Some(slab) = image_slab([a, b, c, d], [l, r], &active, &crossings, &mut budget)?
                    && let Some(slabs) = slabs.as_mut()
                {
                    if !keep(&mut budget, slabs.len().saturating_add(1).saturating_mul(4), 4) {
                        return None;
                    }
                    slabs.push(slab);
                }
                Some(())
            };
            for pair in xs.chunks(2) {
                if let [l, r] = pair {
                    emit(l, r)?;
                }
            }
        }
    }
    Some((out, true))
}

fn raw_fill_edges(loops: &[Vec<Vec2>], budget: &mut Option<&mut WorkBudget>) -> Option<Vec<RawEdge>> {
    let mut edges: Vec<RawEdge> = Vec::new();
    for l in loops {
        let n = l.len();
        if n < 3 {
            continue;
        }
        if !spend(budget, n) {
            return None;
        }
        if !keep(budget, n.saturating_mul(2), n) {
            return None;
        }
        for i in 0..n {
            let (Some(&a), Some(&b)) = (l.get(i), l.get((i + 1) % n)) else { continue };
            if a.y != b.y && a.is_finite() && b.is_finite() {
                if !keep(budget, edges.len().saturating_add(1), 1) {
                    return None;
                }
                edges.push(if a.y < b.y { ((a, b), 1) } else { ((b, a), -1) });
            }
        }
    }
    edges = raw_parity_edges(edges, budget)?;
    Some(edges)
}

fn raw_parity_edges(edges: Vec<RawEdge>, budget: &mut Option<&mut WorkBudget>) -> Option<Vec<RawEdge>> {
    // Identical undirected sides cancel under even-odd fill. Do this before the slab scan:
    // dense repetitions then cost input sorting, rather than quadratic active-edge scans.
    // Different splits are intentionally left for the shared fill calculation to resolve.
    if !spend(budget, sort_cost(edges.len()).saturating_mul(2)) {
        return None;
    }
    let key = |p: Vec2| (if p.x == 0.0 { 0 } else { p.x.to_bits() }, if p.y == 0.0 { 0 } else { p.y.to_bits() });
    let mut odd = std::collections::BTreeMap::new();
    for ((a, b), wind) in edges {
        let pair = (key(a), key(b));
        if odd.remove(&pair).is_none() {
            odd.insert(pair, ((a, b), wind));
        }
    }
    Some(odd.into_values().collect())
}

fn slab_crossings(active: &[RawEdge], ya: f64, yb: f64, crossings: &[RawCrossing], budget: &mut Option<&mut WorkBudget>) -> Option<Vec<Crossing>> {
    if !spend(budget, active.len().saturating_mul(crossings.len()).saturating_mul(4)) {
        return None;
    }
    if !keep(budget, active.len(), sort_cost(active.len())) {
        return None;
    }
    let mut xs: Vec<Crossing> = active
        .iter()
        .map(|(e, wind)| {
            let (a, b) = (raw_x_at(e, ya, crossings), raw_x_at(e, yb, crossings));
            (a * 0.5 + b * 0.5, a, b, *wind)
        })
        .collect();
    if !spend(budget, xs.len()) {
        return None;
    }
    if xs.iter().any(|v| !v.0.is_finite() || !v.1.is_finite() || !v.2.is_finite()) {
        return None;
    }
    xs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.total_cmp(&b.2)));
    Some(xs)
}

/// One actual side crossing retained through the shared slab split. It is used only by raw
/// image masks; normal fill arithmetic and its simplifications stay unchanged.
struct RawCrossing {
    point: Vec2,
    sides: [(Vec2, Vec2); 2],
}

// A crossing is one vertex even when interpolation on its two source lines rounds
// differently. Retain that event for both subslabs instead of inverting the lower tip.
fn retain_raw_crossing(
    pair: [&Crossing; 2],
    active: &[RawEdge],
    (ya, yb): (f64, f64),
    y: f64,
    crossings: &mut Vec<RawCrossing>,
    budget: &mut Option<&mut WorkBudget>,
) -> Option<bool> {
    let [l, r] = pair;
    let left = raw_side(l, active, ya, yb, crossings, budget)?;
    let right = raw_side(r, active, ya, yb, crossings, budget)?;
    if crate::image_region::same_line(left, right)? {
        return Some(false);
    }
    if !spend(budget, crossings.len().saturating_mul(8)) {
        return None;
    }
    let point = Vec2::new(raw_x_at(&left, y, crossings) * 0.5 + raw_x_at(&right, y, crossings) * 0.5, y);
    if !point.is_finite() {
        return None;
    }
    if crossings.iter().any(|c| c.point.y == y && (c.sides.contains(&left) || c.sides.contains(&right)) && c.point != point) {
        return None;
    }
    if !keep(budget, crossings.len().saturating_add(1).saturating_mul(5), 5) {
        return None;
    }
    crossings.push(RawCrossing { point, sides: [left, right] });
    Some(true)
}

fn raw_x_at(e: &(Vec2, Vec2), y: f64, crossings: &[RawCrossing]) -> f64 {
    if y == e.0.y {
        e.0.x
    } else if y == e.1.y {
        e.1.x
    } else if let Some(c) = crossings.iter().find(|c| c.point.y == y && c.sides.contains(e)) {
        c.point.x
    } else {
        x_at(e, y)
    }
}

fn raw_side(
    x: &Crossing,
    active: &[RawEdge],
    ya: f64,
    yb: f64,
    crossings: &[RawCrossing],
    budget: &mut Option<&mut WorkBudget>,
) -> Option<(Vec2, Vec2)> {
    if !spend(budget, active.len().saturating_mul(2usize.saturating_add(crossings.len().saturating_mul(4)))) {
        return None;
    }
    active.iter().map(|(e, _)| *e).find(|e| raw_x_at(e, ya, crossings) == x.1 && raw_x_at(e, yb, crossings) == x.2)
}

fn image_slab(
    corners: [Vec2; 4],
    pair: [&Crossing; 2],
    active: &[RawEdge],
    crossings: &[RawCrossing],
    budget: &mut Option<&mut WorkBudget>,
) -> Option<Option<Slab>> {
    let [l, r] = pair;
    let left = raw_side(l, active, corners[0].y, corners[2].y, crossings, budget)?;
    let right = raw_side(r, active, corners[0].y, corners[2].y, crossings, budget)?;
    if crate::image_region::same_line(left, right)? {
        return Some(None);
    }
    if l.1 > r.1 || l.2 > r.2 || (l.1 == r.1 && l.2 == r.2) {
        return None;
    }
    Some(Some(Slab { corners, sides: [left, right] }))
}

/// Where two raw edges ordered `l` before `r` at the slab's middle swap sides, strictly inside
/// the slab. Each entry is (x at the middle, x at `ya`, x at `yb`).
fn crossing_y(l: &Crossing, r: &Crossing, ya: f64, yb: f64, exact: bool) -> Option<f64> {
    let (da, db) = (l.1 - r.1, l.2 - r.2);
    if da <= 0.0 && db <= 0.0 {
        return None;
    }
    let t = da / (da - db);
    if !t.is_finite() {
        return None;
    }
    let y = ya + (yb - ya) * t;
    (y > ya && y < yb && (exact || (y - ya > 1e-12 && yb - y > 1e-12))).then_some(y)
}

/// How near two edges' ends at a slab's bottom and top are for the non-zero rule to take them as
/// one: a billionth of the thickest loop's local width (`4 * area / perimeter`, which stays near a
/// band's width however long or rotated it is, unlike the region's largest extent), plus 64 ULPs
/// of the largest coordinate magnitude so touching pieces far from the origin still meet.
fn nonzero_close(loops: &[Vec<Vec2>], edges: &[(Vec2, Vec2)]) -> f64 {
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
    let far = edges.iter().flat_map(|(a, b)| [a.x, a.y, b.x, b.y]).fold(0.0f64, |m, v| m.max(v.abs()));
    local * 1e-9 + far * 64.0 * f64::EPSILON
}

/// How many extra slab boundaries crossings may add over one region.
const MAX_CROSSING_CUTS: usize = 100_000;

/// An edge across a slab: its x at the slab's middle, at its bottom and at its top, and its index.
type Cross = (f64, f64, f64, usize);

/// The trapezoids the slabs pair edges into. Each is carried up from slab to slab while the same
/// two edges bound it, and emitted as two triangles once they don't: the trapezoids of one pair in
/// a row of slabs lie between the same two straight edges, so they cover what the one trapezoid
/// from the bottom of the first to the top of the last does. Where two loops touch along an edge,
/// the trapezoids on both sides of it are cut at every slab as before, so they share that edge
/// piece by piece and the fill's outline ([`crate::outline`]) runs round both loops, not between.
struct Runs {
    /// For each edge, the right edge and the bottom of the trapezoid open with it on the left.
    open: Vec<Option<(usize, f64)>>,
    /// The left edges of the open trapezoids, left to right.
    lefts: Vec<usize>,
    /// For each edge, the last slab its trapezoid went on into.
    kept: Vec<usize>,
    /// Slabs seen, and the top of the last one.
    slabs: usize,
    top: f64,
}

impl Runs {
    fn check_new(edges: usize, budget: &mut Option<&mut WorkBudget>) -> Option<()> {
        keep(budget, edges, edges.saturating_mul(2)).then_some(())
    }

    fn new(edges: usize) -> Runs {
        Runs { open: vec![None; edges], lefts: Vec::new(), kept: vec![0; edges], slabs: 0, top: 0.0 }
    }

    /// Points the open trapezoids add when they end.
    fn points(&self) -> usize {
        self.lefts.len().saturating_mul(6)
    }

    /// Slab `ya..yb` (just above the last one) with the edges across it in order, `xs`: each pair
    /// bounds a trapezoid of the region. One the same two edges bounded in the slab below goes on
    /// up; the others there end at `ya`. A pair that crosses in the slab (crossings are left
    /// unsplit past `MAX_CROSSING_CUTS`), or with an edge on an edge of the pair beside it, is
    /// not carried on: its part of the slab is emitted on its own, as every slab was before.
    fn slab(
        &mut self,
        out: &mut Vec<Vec2>,
        edges: &[(Vec2, Vec2)],
        xs: &[Cross],
        ya: f64,
        yb: f64,
        budget: &mut Option<&mut WorkBudget>,
    ) -> Option<()> {
        if !spend(budget, xs.len()) {
            return None;
        }
        self.slabs += 1;
        let pairs = || xs.as_chunks::<2>().0.iter().enumerate().map(|(k, [l, r])| (k, l, r));
        let on = |e: Option<&Cross>, f: &Cross| e.is_some_and(|e| e.1 == f.1 && e.2 == f.2);
        let carried = |k: usize, l: &Cross, r: &Cross| {
            let before = (2 * k).checked_sub(1).and_then(|i| xs.get(i));
            l.1 <= r.1 && l.2 <= r.2 && !on(before, l) && !on(xs.get(2 * k + 2), r)
        };
        for (k, l, r) in pairs() {
            if carried(k, l, r)
                && self.open.get(l.3).copied().flatten().is_some_and(|(right, _)| right == r.3)
                && let Some(k) = self.kept.get_mut(l.3)
            {
                *k = self.slabs;
            }
        }
        self.end(out, edges, ya, budget)?;
        for (k, l, r) in pairs() {
            if carried(k, l, r) {
                if self.kept.get(l.3) != Some(&self.slabs)
                    && let Some(o) = self.open.get_mut(l.3)
                {
                    *o = Some((r.3, ya));
                }
                if !keep(budget, self.lefts.len().saturating_add(1), 1) {
                    return None;
                }
                self.lefts.push(l.3);
            } else {
                trapezoid(out, l, r, ya, yb, budget)?;
            }
        }
        self.top = yb;
        Some(())
    }

    /// End at `y` the open trapezoids that did not go on into the current slab.
    fn end(&mut self, out: &mut Vec<Vec2>, edges: &[(Vec2, Vec2)], y: f64, budget: &mut Option<&mut WorkBudget>) -> Option<()> {
        for &l in &self.lefts {
            if self.kept.get(l) == Some(&self.slabs) {
                continue;
            }
            let Some((r, y0)) = self.open.get_mut(l).and_then(Option::take) else { continue };
            if let (Some(le), Some(re)) = (edges.get(l), edges.get(r)) {
                if !keep(budget, out.len().saturating_add(6), 6) {
                    return None;
                }
                let (a, b) = (Vec2::new(x_at(le, y0), y0), Vec2::new(x_at(re, y0), y0));
                let (c, d) = (Vec2::new(x_at(re, y), y), Vec2::new(x_at(le, y), y));
                out.extend_from_slice(&[a, b, c, a, c, d]);
            }
        }
        self.lefts.clear();
        Some(())
    }

    /// End every open trapezoid at the top of the last slab.
    fn finish(&mut self, out: &mut Vec<Vec2>, edges: &[(Vec2, Vec2)], budget: &mut Option<&mut WorkBudget>) -> Option<()> {
        self.slabs += 1;
        let top = self.top;
        self.end(out, edges, top, budget)
    }
}

/// The trapezoid edges `l` and `r` bound over slab `ya..yb`, as two triangles.
fn trapezoid(out: &mut Vec<Vec2>, l: &Cross, r: &Cross, ya: f64, yb: f64, budget: &mut Option<&mut WorkBudget>) -> Option<()> {
    if !keep(budget, out.len().saturating_add(6), 6) {
        return None;
    }
    let (a, b, c, d) = (Vec2::new(l.1, ya), Vec2::new(r.1, ya), Vec2::new(r.2, yb), Vec2::new(l.2, yb));
    out.extend_from_slice(&[a, b, c, a, c, d]);
    Some(())
}

fn x_at(e: &(Vec2, Vec2), y: f64) -> f64 {
    let t = (y - e.0.y) / (e.1.y - e.0.y);
    e.0.x + (e.1.x - e.0.x) * t
}

/// Where two edges ordered `l` before `r` at the slab's middle swap sides, if that happens
/// strictly inside the slab, clear of its boundary slivers.
fn crossing_y_tol(l: &Cross, r: &Cross, ya: f64, yb: f64) -> Option<f64> {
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

    /// Trapezoids carried however much work it takes, as before the carry budget.
    const ALWAYS: Carry = Carry { floor: usize::MAX, per_point: usize::MAX };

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
        // but visits ~16M active edges without MAX_NONZERO_VISITS.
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
    fn triangle_area() {
        let t = triangulate_evenodd(&[vec![Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(0.0, 3.0)]]);
        assert!((area(&t) - 6.0).abs() < 1e-9);
    }

    #[test]
    fn a_bounded_triangulation_spends_its_work_and_stops_whole() {
        let outer = vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)];
        let hole = vec![Vec2::new(4.0, 4.0), Vec2::new(6.0, 4.0), Vec2::new(6.0, 6.0), Vec2::new(4.0, 6.0)];
        let loops = vec![outer, hole];
        let unbounded = triangulate_evenodd(&loops);
        let mut enough = WorkBudget::new(MAX_CROSSING_CUTS.saturating_mul(64), usize::MAX);
        let bounded = triangulate_evenodd_bounded(&loops, &mut enough).expect("a generous budget finishes the region");
        assert_eq!(bounded, unbounded, "a bounded run returns exactly the unbounded triangles");
        assert!(enough.spent() > 0, "the bounded run records its work");
        // One unit short of the observed spend: refused before any partial list is returned.
        let spent = enough.spent();
        let mut short = WorkBudget::new(spent.saturating_sub(1), usize::MAX);
        assert!(triangulate_evenodd_bounded(&loops, &mut short).is_none(), "a budget one unit short returns no partial triangulation");
        // The output cap is checked before an append, not after the list is built.
        let mut capped = WorkBudget::new(MAX_CROSSING_CUTS.saturating_mul(64), 3);
        assert!(triangulate_evenodd_bounded(&loops, &mut capped).is_none(), "a region past the output cap is refused");
        assert!(capped.peak() > capped.out_cap(), "the attempted list is recorded before the refusal");
    }

    #[test]
    fn raw_crossing_slabs_share_one_tip_and_remain_bounded() {
        let outline = [Vec2::ZERO, Vec2::new(100., 0.), Vec2::new(0., 40.), Vec2::new(40., 40.)];
        let mut work = WorkBudget::new(16_000_000, 65_536);
        let slabs = image_slabs(&outline, &mut work).expect("the two painted lobes resolve");
        assert_eq!(slabs.len(), 2);
        let [lower, upper] = slabs.as_slice() else { panic!("two lobes") };
        assert_eq!(lower.corners[2], lower.corners[3], "the lower tip is one crossing event");
        assert_eq!(upper.corners[0], upper.corners[1], "the upper tip is one crossing event");
        assert_eq!(lower.corners[2], upper.corners[0], "both lobes share that event");
        for slab in &slabs {
            let [a, b, c, d] = slab.corners;
            let tris = [a, b, c, a, c, d];
            assert!(area(&tris) > 0., "both lobes have painted area");
        }
        let mut short = WorkBudget::new(work.spent().saturating_sub(1), 65_536);
        assert!(image_slabs(&outline, &mut short).is_none(), "one unit short cannot certify a partial mask");
        let active = vec![((outline[0], outline[3]), 1), ((outline[1], outline[2]), -1)];
        let mut crossings = Vec::new();
        let xs = slab_crossings(&active, 0.0, 40.0, &crossings, &mut None).expect("the active sides cross");
        let y = crossing_y(&xs[0], &xs[1], 0.0, 40.0, true).expect("the crossing is strictly between the slab bounds");
        let mut capped = WorkBudget::new(16_000_000, 4);
        assert!(retain_raw_crossing([&xs[0], &xs[1]], &active, (0.0, 40.0), y, &mut crossings, &mut Some(&mut capped)).is_none());
        assert!(crossings.is_empty(), "the crossing is refused before storing it");
        let mut funded = WorkBudget::new(16_000_000, 5);
        assert_eq!(retain_raw_crossing([&xs[0], &xs[1]], &active, (0.0, 40.0), y, &mut crossings, &mut Some(&mut funded)), Some(true));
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

    /// One loop of `k` thin strips leaning right and `k` leaning left across the band
    /// 0 <= y <= 1024, joined along its bottom (horizontal edges, which bound no slab). Every
    /// strip of one family crosses every strip of the other, at heights that are multiples of 1/4,
    /// so the pairing of its edges changes about a million times (at 512 strips a side) for a few
    /// thousand cuts. 512 strips a side, the 4,096 points a clip outline keeps, still pass the fill
    /// cap with trapezoids carried on (#3636).
    pub(crate) fn lattice(k: usize) -> Vec<Vec2> {
        let (h, w) = (1024.0, 0.5);
        let mut pts = Vec::with_capacity(8 * k);
        for i in 0..k {
            let x = i as f64;
            pts.extend([Vec2::new(x, 0.0), Vec2::new(x + h, h), Vec2::new(x + h + w, h), Vec2::new(x + w, 0.0)]);
        }
        for j in 0..k {
            let x = (k + j) as f64;
            pts.extend([Vec2::new(x, 0.0), Vec2::new(x - h, h), Vec2::new(x - h + w, h), Vec2::new(x + w, 0.0)]);
        }
        pts
    }

    /// The parts of the line at height `y` that `tris` cover, merged where they meet (within
    /// `eps`), and the length they cover more than once: none, for triangles that don't overlap.
    fn line_cover(tris: &[Vec2], y: f64, eps: f64) -> (Vec<(f64, f64)>, f64) {
        let mut spans: Vec<(f64, f64)> = Vec::new();
        for [p, q, r] in tris.as_chunks::<3>().0 {
            let xs: Vec<f64> = [(p, q), (q, r), (r, p)]
                .into_iter()
                .filter(|(a, b)| (a.y > y) != (b.y > y))
                .map(|(a, b)| a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x))
                .collect();
            if let (Some(lo), Some(hi)) = (xs.iter().copied().reduce(f64::min), xs.iter().copied().reduce(f64::max)) {
                spans.push((lo, hi));
            }
        }
        let total: f64 = spans.iter().map(|(a, b)| b - a).sum();
        let merged = merge_spans(spans, eps);
        let union: f64 = merged.iter().map(|(a, b)| b - a).sum();
        (merged, (total - union).max(0.0))
    }

    /// The parts of the line at height `y` inside the even-odd region of `loops`, merged where they
    /// meet: the oracle, from the loops alone.
    fn line_inside(loops: &[Vec<Vec2>], y: f64, eps: f64) -> Vec<(f64, f64)> {
        let mut xs: Vec<f64> = Vec::new();
        for l in loops.iter().filter(|l| l.len() >= 3) {
            for (i, a) in l.iter().enumerate() {
                let b = l[(i + 1) % l.len()];
                if (a.y > y) != (b.y > y) {
                    xs.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        merge_spans(xs.as_chunks::<2>().0.iter().map(|&[l, r]| (l, r)).collect(), eps)
    }

    fn merge_spans(mut spans: Vec<(f64, f64)>, eps: f64) -> Vec<(f64, f64)> {
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out: Vec<(f64, f64)> = Vec::new();
        for (a, b) in spans {
            match out.last_mut() {
                Some(last) if a <= last.1 + eps => last.1 = last.1.max(b),
                _ => out.push((a, b)),
            }
        }
        out
    }

    /// The length covered by exactly one of `a` and `b`.
    fn differ(a: &[(f64, f64)], b: &[(f64, f64)]) -> f64 {
        let mut xs: Vec<f64> = a.iter().chain(b).flat_map(|&(l, r)| [l, r]).collect();
        xs.sort_by(f64::total_cmp);
        let within = |s: &[(f64, f64)], x: f64| s.iter().any(|&(l, r)| l < x && x < r);
        xs.windows(2).filter(|w| within(a, (w[0] + w[1]) / 2.0) != within(b, (w[0] + w[1]) / 2.0)).map(|w| w[1] - w[0]).sum()
    }

    /// `tris` cover the even-odd region of `loops`, once, and nothing else: checked on `lines`
    /// horizontal lines across it (off every vertex), to within rounding of its coordinates.
    fn assert_fills(loops: &[Vec<Vec2>], tris: &[Vec2], lines: usize) {
        let pts = || loops.iter().flatten().copied();
        let (Some(lo), Some(hi)) = (pts().map(|p| p.y).reduce(f64::min), pts().map(|p| p.y).reduce(f64::max)) else {
            assert!(tris.is_empty());
            return;
        };
        let scale = pts().map(|p| p.x.abs()).fold(hi - lo, f64::max);
        let eps = 1e-12 * scale;
        for k in 0..lines {
            let y = lo + (hi - lo) * (k as f64 + 0.6180) / lines as f64;
            let (have, twice) = line_cover(tris, y, eps);
            let want = line_inside(loops, y, eps);
            let tol = eps * (have.len() + want.len() + 2) as f64;
            let d = differ(&have, &want);
            assert!(d <= tol && twice <= tol, "at y = {y}: {d} covered wrongly, {twice} twice (tolerance {tol})");
        }
    }

    /// Self-crossing stars fill whole with their even-odd coverage. Each of a star's n(n-3)/2
    /// crossings and n vertices ends at most two trapezoids, of six points each, so the 251-point
    /// star of #3636, whose slabs alone made 23 million points, stays far inside the fill cap.
    #[test]
    fn stars_fill_whole_with_their_even_odd_coverage() {
        for n in [21, 121, 251] {
            let (loops, most) = ([star(n)], 12 * (n * (n - 3) / 2 + n));
            let (tris, whole) = triangulate_evenodd_whole(&loops);
            assert!(whole && tris.len() <= most, "star({n}): {} points, whole {whole}", tris.len());
            assert_fills(&loops, &tris, 211);
        }
    }

    /// Holes, an island in a hole, glyph-like outlines (an O, an 8, a contour drawn twice, two
    /// contours overlapping), islands side by side, a comb, and loops sharing or touching edges.
    #[test]
    fn holes_islands_and_glyph_outlines_keep_their_coverage() {
        let sq = |x: f64, y: f64, s: f64| vec![Vec2::new(x, y), Vec2::new(x + s, y), Vec2::new(x + s, y + s), Vec2::new(x, y + s)];
        let ring = |cx: f64, cy: f64, rx: f64, ry: f64, n: usize, back: bool| -> Vec<Vec2> {
            let dir = if back { -1.0 } else { 1.0 };
            (0..n)
                .map(|i| {
                    Vec2::new(
                        cx + rx * (dir * std::f64::consts::TAU * i as f64 / n as f64).cos(),
                        cy + ry * (dir * std::f64::consts::TAU * i as f64 / n as f64).sin(),
                    )
                })
                .collect()
        };
        let eight_outline: Vec<Vec2> =
            ring(0.0, 250.0, 200.0, 250.0, 64, false).into_iter().chain(ring(0.0, -250.0, 220.0, 260.0, 64, false)).collect();
        let comb = std::iter::once(Vec2::ZERO)
            .chain((0..300).flat_map(|k| {
                let x = 2.0 * k as f64;
                [Vec2::new(x, 10.0), Vec2::new(x + 1.0, 10.0), Vec2::new(x + 1.0, 1.0), Vec2::new(x + 2.0, 1.0)]
            }))
            .chain(std::iter::once(Vec2::new(600.0, 0.0)))
            .collect::<Vec<_>>();
        let islands: Vec<Vec<Vec2>> = (0..100).map(|k| sq((k % 10) as f64 * 3.0, (k / 10) as f64 * 3.0 + (k % 10) as f64 * 0.01, 2.0)).collect();
        let cases: Vec<Vec<Vec<Vec2>>> = vec![
            vec![sq(0.0, 0.0, 10.0), sq(2.0, 2.0, 6.0), sq(3.0, 3.0, 4.0), sq(4.0, 4.0, 2.0)],
            vec![ring(500.0, 350.0, 500.0, 350.0, 128, false), ring(500.0, 350.0, 250.0, 150.0, 128, true)],
            vec![eight_outline, ring(0.0, 250.0, 100.0, 150.0, 48, true), ring(0.0, -250.0, 120.0, 160.0, 48, true)],
            vec![ring(0.0, 0.0, 300.0, 300.0, 96, false), ring(0.0, 0.0, 300.0, 300.0, 96, false)],
            vec![ring(0.0, 0.0, 300.0, 120.0, 96, false), ring(0.0, 0.0, 120.0, 300.0, 96, false)],
            islands,
            vec![comb],
            vec![sq(0.0, 0.0, 1.0), sq(1.0, 0.0, 1.0), sq(0.5, 1.0, 1.0), sq(2.0, 2.0, 1.0)],
        ];
        for loops in cases {
            assert_fills(&loops, &triangulate_evenodd(&loops), 157);
        }
    }

    /// Degenerate input keeps its coverage: points repeated or on the edges, vertical edges, a
    /// near-horizontal edge, a spike, loops with no area, crossings at vertex heights.
    #[test]
    fn degenerate_and_collinear_edges_keep_their_coverage() {
        let p = Vec2::new;
        let cases: Vec<Vec<Vec<Vec2>>> = vec![
            vec![vec![p(0.0, 0.0), p(5.0, 0.0), p(10.0, 0.0), p(10.0, 5.0), p(10.0, 10.0), p(5.0, 10.0), p(0.0, 10.0), p(0.0, 5.0)]],
            vec![vec![p(0.0, 0.0), p(0.0, 0.0), p(10.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0), p(0.0, 10.0)]],
            vec![vec![p(0.0, 0.0), p(10.0, 1e-16), p(10.0, 10.0), p(0.0, 10.0)]],
            vec![vec![p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(5.0, 10.0), p(5.0, 20.0), p(5.0, 10.0), p(0.0, 10.0)]],
            vec![vec![p(0.0, 0.0), p(5.0, 5.0), p(10.0, 10.0)], vec![p(0.0, 0.0), p(4.0, 4.0), p(0.0, 0.0)]],
            vec![vec![p(0.0, 0.0), p(4.0, 4.0), p(4.0, 0.0), p(0.0, 4.0), p(2.0, 6.0), p(-2.0, 2.0)]],
            vec![vec![p(0.0, 0.0), p(2.0, 0.0), p(2.0, 2.0), p(0.0, 2.0)], vec![p(2.0, 2.0), p(4.0, 2.0), p(4.0, 4.0), p(2.0, 4.0)]],
        ];
        for loops in cases {
            assert_fills(&loops, &triangulate_evenodd(&loops), 97);
        }
        let flat = triangulate_evenodd(&[vec![p(0.0, 0.0), p(5.0, 5.0), p(10.0, 10.0)]]);
        assert!(area(&flat) < 1e-12, "{}", area(&flat));
    }

    /// Random loops, crossing themselves and each other, at random and at grid points (vertices and
    /// crossings at shared heights, edges overlapping), keep their even-odd coverage.
    #[test]
    fn random_loops_keep_their_coverage() {
        let mut s = 0x2545_F491_4F6C_DD1Du64;
        let mut rnd = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        for case in 0..60 {
            let grid = case % 2 == 1;
            let loops: Vec<Vec<Vec2>> = (0..1 + case % 3)
                .map(|_| {
                    (0..3 + case % 29)
                        .map(|_| {
                            let (x, y) = if grid { ((rnd() * 10.0).round(), (rnd() * 10.0).round()) } else { (rnd() * 100.0, rnd() * 100.0) };
                            Vec2::new(x, y)
                        })
                        .collect()
                })
                .collect();
            assert_fills(&loops, &triangulate_evenodd(&loops), 61);
        }
    }

    /// Far from the origin and at huge sizes the coverage is kept to the precision of the input
    /// (features stay far larger than the rounding of their coordinates, so a lost one shows).
    #[test]
    fn huge_coordinates_keep_their_coverage() {
        let moved =
            |loops: &[Vec<Vec2>], scale: f64, by: Vec2| loops.iter().map(|l| l.iter().map(|p| *p * scale + by).collect()).collect::<Vec<Vec<Vec2>>>();
        let hole = vec![
            vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)],
            vec![Vec2::new(4.0, 4.0), Vec2::new(6.0, 4.0), Vec2::new(6.0, 6.0), Vec2::new(4.0, 6.0)],
        ];
        for loops in [vec![star(121)], hole] {
            for (scale, by) in [(1.0, Vec2::new(1e9, -1e9)), (1e12, Vec2::ZERO), (1e6, Vec2::new(3e15, 3e15))] {
                let far = moved(&loops, scale, by);
                assert_fills(&far, &triangulate_evenodd(&far), 101);
            }
        }
    }

    /// Past its cap a fill stops before the slab that would take it past, its open trapezoids
    /// ended there, and says so: it covers what the whole fill does below that height and nothing
    /// above. A cap the whole fill fits leaves nothing out, as does one passed only by a sliver too
    /// thin to make a slab of its own (#3636).
    #[test]
    fn filling_stops_past_its_cap_and_says_so() {
        let loops = [star(21)];
        let (all, whole) = triangulate_evenodd_within(&loops, usize::MAX);
        assert!(whole && all.len() > 300, "{}", all.len());
        assert_eq!(triangulate_evenodd_whole(&loops), (all.clone(), true));
        assert_eq!(triangulate_evenodd(&loops), all);
        assert_eq!(triangulate_evenodd_within(&loops, all.len()), (all.clone(), true));
        let (cut, whole) = triangulate_evenodd_within(&loops, all.len() / 2);
        let top = cut.iter().map(|p| p.y).fold(f64::MIN, f64::max);
        assert!(!whole && cut.len() > all.len() / 2 && cut.len() < all.len() && top < 900.0, "{} of {} points, up to {top}", cut.len(), all.len());
        // The open trapezoids count towards the cap: it is passed by no more than the two that one
        // crossing or vertex can start.
        assert!(cut.len() <= all.len() / 2 + 12, "{} past {}", cut.len(), all.len() / 2);
        for k in 0..97 {
            let y = -1000.0 + 2000.0 * (k as f64 + 0.6180) / 97.0;
            let (part, _) = line_cover(&cut, y, 1e-9);
            if y < top {
                assert!(differ(&part, &line_cover(&all, y, 1e-9).0) < 1e-6, "at y = {y}");
            } else {
                assert!(part.is_empty(), "at y = {y}");
            }
        }
        let square = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)];
        let sliver = vec![Vec2::new(0.0, 5.0), Vec2::new(1.0, 5.0 + 1e-13), Vec2::new(2.0, 5.0)];
        let (tris, whole) = triangulate_evenodd_within(&[square, sliver], 5);
        assert!(whole && tris.len() == 6, "{tris:?}");
    }

    /// The slabs between vertex heights paired as they were before trapezoids were carried on, with
    /// no crossing cut: what the filler gives once its crossing cuts run out.
    fn unsplit_slabs(loops: &[Vec<Vec2>]) -> Vec<Vec2> {
        let edges: Vec<(Vec2, Vec2)> = loops
            .iter()
            .filter(|l| l.len() >= 3)
            .flat_map(|l| (0..l.len()).map(move |i| (l[i], l[(i + 1) % l.len()])))
            .filter(|(a, b)| (a.y - b.y).abs() > 1e-15)
            .map(|(a, b)| if a.y < b.y { (a, b) } else { (b, a) })
            .collect();
        let mut ys: Vec<f64> = edges.iter().flat_map(|(a, b)| [a.y, b.y]).collect();
        ys.sort_by(f64::total_cmp);
        ys.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
        let mut out = Vec::new();
        for w in ys.windows(2) {
            let (ya, yb) = (w[0], w[1]);
            let ym = (ya + yb) / 2.0;
            let mut xs: Vec<(f64, f64, f64)> =
                edges.iter().filter(|e| e.0.y <= ym && e.1.y > ym).map(|e| (x_at(e, ym), x_at(e, ya), x_at(e, yb))).collect();
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            for [l, r] in xs.as_chunks::<2>().0 {
                let (a, b, c, d) = (Vec2::new(l.1, ya), Vec2::new(r.1, ya), Vec2::new(r.2, yb), Vec2::new(l.2, yb));
                out.extend_from_slice(&[a, b, c, a, c, d]);
            }
        }
        out
    }

    /// Once its crossing cuts run out, a slab's pairs that cross in it are emitted as they stand,
    /// slab by slab, and the rest carried on: the fill covers what the uncut slabs cover.
    #[test]
    fn crossings_left_unsplit_are_filled_slab_by_slab() {
        for loops in [vec![star(21)], vec![star(121)], vec![lattice(16)]] {
            let (tris, whole, _) = fill_slabs(&loops, Rule::EvenOdd, usize::MAX, 0, usize::MAX, ALWAYS);
            let want = unsplit_slabs(&loops);
            assert!(whole && tris.len() <= want.len(), "{} of {}", tris.len(), want.len());
            let (lo, hi) = (-1000.0, 1024.0);
            for k in 0..97 {
                let y = lo + (hi - lo) * (k as f64 + 0.6180) / 97.0;
                let ((have, h2), (cover, w2)) = (line_cover(&tris, y, 1e-9), line_cover(&want, y, 1e-9));
                assert!(differ(&have, &cover) < 1e-6 && (h2 - w2).abs() < 1e-6, "at y = {y}");
            }
        }
    }

    /// `n` thin tall rectangles staggered in height, side by side: each keeps its pair of edges from
    /// slab to slab, so the fill is 6 points a rectangle, but there are 2n - 1 slabs and every pass
    /// over one visits every rectangle across it, 2n² edges in all.
    fn staggered(n: usize) -> Vec<Vec<Vec2>> {
        (0..n)
            .map(|i| {
                let (x, y) = (3.0 * i as f64, i as f64 * 1e-6);
                vec![Vec2::new(x, y), Vec2::new(x + 1.0, y), Vec2::new(x + 1.0, y + 1.0), Vec2::new(x, y + 1.0)]
            })
            .collect()
    }

    /// Past its work bound a fill stops before the pass that would take it past, its open
    /// trapezoids ended there, and says so, as past the point cap: it covers what the whole fill
    /// does below that height and nothing above. A bound the fill's passes fit in leaves nothing
    /// out. Carried trapezoids add no points, so only this bound stops the passes over staggered
    /// rectangles (#3636).
    #[test]
    fn filling_stops_past_its_work_bound_and_says_so() {
        let n = 200;
        let loops = staggered(n);
        let needed = 2 * n * n;
        let (all, whole, _) = fill_slabs(&loops, Rule::EvenOdd, usize::MAX, MAX_CROSSING_CUTS, needed, ALWAYS);
        assert!(whole && all.len() == 6 * n, "{} points", all.len());
        assert_eq!(fill_slabs(&loops, Rule::EvenOdd, usize::MAX, MAX_CROSSING_CUTS, usize::MAX, ALWAYS), (all.clone(), true, needed));
        let top = |tris: &[Vec2]| tris.iter().map(|p| p.y).fold(f64::MIN, f64::max);
        // One visit short: the last slab, across the last rectangle's top, is left out.
        let (cut, whole, _) = fill_slabs(&loops, Rule::EvenOdd, usize::MAX, MAX_CROSSING_CUTS, needed - 1, ALWAYS);
        assert!(!whole && cut.len() == all.len() && top(&cut) < top(&all), "{} points up to {}", cut.len(), top(&cut));
        let (cut, whole, _) = fill_slabs(&loops, Rule::EvenOdd, usize::MAX, MAX_CROSSING_CUTS, needed / 2, ALWAYS);
        let top = top(&cut);
        assert!(!whole && top < 1.0, "up to {top}");
        for k in 0..37 {
            let y = top * (k as f64 + 0.6180) / 37.0;
            assert!(differ(&line_cover(&cut, y, 1e-9).0, &line_cover(&all, y, 1e-9).0) < 1e-9, "at y = {y}");
        }
        assert!(line_cover(&cut, 0.5, 1e-9).0.is_empty());
    }

    /// Passes that only cut a slab at its crossings count towards the work bound too: a bowtie's
    /// one slab is passed over three times (to find the crossing, then once for each part), 12
    /// edge visits; with 11 its upper half is left out.
    #[test]
    fn crossing_cut_passes_count_towards_the_work_bound() {
        let loops = [vec![Vec2::new(0.0, 0.0), Vec2::new(2.0, 2.0), Vec2::new(2.0, 0.0), Vec2::new(0.0, 2.0)]];
        let (all, whole, _) = fill_slabs(&loops, Rule::EvenOdd, usize::MAX, MAX_CROSSING_CUTS, 12, ALWAYS);
        assert!(whole && (area(&all) - 2.0).abs() < 1e-12, "{}", area(&all));
        let (cut, whole, _) = fill_slabs(&loops, Rule::EvenOdd, usize::MAX, MAX_CROSSING_CUTS, 11, ALWAYS);
        let top = cut.iter().map(|p| p.y).fold(f64::MIN, f64::max);
        assert!(!whole && (area(&cut) - 1.0).abs() < 1e-12 && top <= 1.0, "{} up to {top}", area(&cut));
    }

    /// With trapezoids carried however much work it takes, staggered rectangles as in the review of
    /// #3733 (6,000 of them, enough to pass the work bound) stop at the work bound and say so,
    /// rather than visiting every edge of every slab.
    #[test]
    fn staggered_rectangles_stop_at_the_work_bound() {
        let n = 6_000;
        assert!(2 * n * n > MAX_FILL_VISITS);
        let (tris, whole, visits) = fill_slabs(&staggered(n), Rule::EvenOdd, MAX_FILL_POINTS, MAX_CROSSING_CUTS, MAX_FILL_VISITS, ALWAYS);
        // Stopped below the last rectangle's top, 1 + (n - 1) / 1,000,000, by the pass that took
        // the visits past the bound, of at most 2n edges.
        let top = tris.iter().map(|p| p.y).fold(f64::MIN, f64::max);
        assert!(!whole && top < 1.0 + (n - 1) as f64 * 1e-6, "{} points up to {top}", tris.len());
        assert!(visits > MAX_FILL_VISITS && visits <= MAX_FILL_VISITS + 2 * n, "{visits} visits");
    }

    /// Trapezoids never carried: from its first pass a fill goes on slab by slab, as every fill
    /// did before trapezoids were carried.
    const SLAB_BY_SLAB: Carry = Carry { floor: 0, per_point: 0 };

    /// `n` thin rectangles side by side sharing their bottom, with tops staggered in height: the
    /// first slab opens a trapezoid for each, and every slab above visits every rectangle still
    /// across it.
    fn same_bottom(n: usize) -> Vec<Vec<Vec2>> {
        (0..n)
            .map(|i| {
                let (x, top) = (3.0 * i as f64, 1.0 + i as f64 * 1e-6);
                vec![Vec2::new(x, 0.0), Vec2::new(x + 1.0, 0.0), Vec2::new(x + 1.0, top), Vec2::new(x, top)]
            })
            .collect()
    }

    /// 100,000 rectangles (200,000 edges), staggered in height as in the review of #3733 or
    /// sharing their bottom, under the carry budget the filler runs with: their passes visit far
    /// more edges than their trapezoids make points, so they go on slab by slab and stop at the
    /// point cap, not at the work bound, after about as many visits as filled slab by slab from the
    /// start (2,266,530 against 2,003,640, and 2,399,868 for both; allowed up to 1.25 times as
    /// many here), and at least as high.
    #[test]
    fn hostile_rectangles_go_on_slab_by_slab_within_the_carry_budget() {
        let top = |tris: &[Vec2]| tris.iter().map(|p| p.y).fold(f64::MIN, f64::max);
        for (name, loops) in [("staggered", staggered(100_000)), ("sharing their bottom", same_bottom(100_000))] {
            let (old, old_whole, old_visits) = fill_slabs(&loops, Rule::EvenOdd, MAX_FILL_POINTS, MAX_CROSSING_CUTS, MAX_FILL_VISITS, SLAB_BY_SLAB);
            let old_top = top(&old);
            drop(old);
            let (tris, whole, visits) = fill_slabs(&loops, Rule::EvenOdd, MAX_FILL_POINTS, MAX_CROSSING_CUTS, MAX_FILL_VISITS, CARRY);
            assert!(!old_whole && !whole && tris.len() > MAX_FILL_POINTS, "{name}: {} points", tris.len());
            assert!(4 * visits <= 5 * old_visits, "{name}: {visits} visits, {old_visits} slab by slab");
            assert!(top(&tris) >= old_top, "{name}: up to {} against {old_top}", top(&tris));
        }
    }

    /// A fill that passes its carry budget goes on slab by slab from there up, with the same
    /// coverage, and is still whole. Carried throughout, 200 staggered rectangles take 2n² visits:
    /// a floor of as many keeps them carried, and one of one fewer fills the last slab on its own
    /// (its rectangle's trapezoid ending below it), 6 points more.
    #[test]
    fn past_its_carry_budget_a_fill_goes_on_slab_by_slab() {
        let n = 200;
        let loops = staggered(n);
        let needed = 2 * n * n;
        let (all, whole, visits) = fill_slabs(&loops, Rule::EvenOdd, usize::MAX, MAX_CROSSING_CUTS, usize::MAX, ALWAYS);
        assert!(whole && visits == needed && all.len() == 6 * n, "{} points, {visits} visits", all.len());
        let floor = |floor| Carry { floor, per_point: 0 };
        assert_eq!(fill_slabs(&loops, Rule::EvenOdd, usize::MAX, MAX_CROSSING_CUTS, usize::MAX, floor(needed)), (all.clone(), true, needed));
        let (last, whole, _) = fill_slabs(&loops, Rule::EvenOdd, usize::MAX, MAX_CROSSING_CUTS, usize::MAX, floor(needed - 1));
        assert!(whole && last.len() == all.len() + 6, "{} points", last.len());
        let (half, whole, _) = fill_slabs(&loops, Rule::EvenOdd, usize::MAX, MAX_CROSSING_CUTS, usize::MAX, floor(needed / 2));
        assert!(whole && half.len() > 10 * all.len(), "{} points", half.len());
        let (old, whole, _) = fill_slabs(&loops, Rule::EvenOdd, usize::MAX, MAX_CROSSING_CUTS, usize::MAX, SLAB_BY_SLAB);
        assert!(whole && old.len() == 6 * n * n, "{} points", old.len());
        // Lines across the fill and inside each of its top slabs, 1e-6 tall, where the last fill
        // goes on slab by slab.
        let across = (0..37).map(|k| (1.0 + (n - 1) as f64 * 1e-6) * (k as f64 + 0.6180) / 37.0);
        let top_slabs = (1..4).map(|k| 1.0 + (n as f64 - 0.5 - k as f64) * 1e-6);
        for y in across.chain(top_slabs) {
            let (want, _) = line_cover(&all, y, 1e-9);
            for tris in [&last, &half, &old] {
                let (have, twice) = line_cover(tris, y, 1e-9);
                assert!(differ(&have, &want) < 1e-9 && twice < 1e-9, "at y = {y}");
            }
        }
    }

    /// Self-crossing stars stay within the carry budget, so their trapezoids are carried throughout:
    /// the 251-point star, and the 501-point star of the review of #3733, the most work of the fills
    /// measured. With a budget well below what it needs the 251-point star goes on slab by slab
    /// from where it passes it, with more points and the same coverage.
    #[test]
    fn stars_stay_within_the_carry_budget() {
        for n in [251, 501] {
            let loops = [star(n)];
            let carried = fill_slabs(&loops, Rule::EvenOdd, MAX_FILL_POINTS, MAX_CROSSING_CUTS, MAX_FILL_VISITS, ALWAYS);
            assert!(carried.1, "star({n}) is whole carried throughout");
            assert!(fill_slabs(&loops, Rule::EvenOdd, MAX_FILL_POINTS, MAX_CROSSING_CUTS, MAX_FILL_VISITS, CARRY) == carried, "star({n})");
        }
        let loops = [star(251)];
        let (all, ..) = fill_slabs(&loops, Rule::EvenOdd, MAX_FILL_POINTS, MAX_CROSSING_CUTS, MAX_FILL_VISITS, ALWAYS);
        let low = Carry { floor: CARRY.floor, per_point: CARRY.per_point / 16 };
        let (fell_back, whole, _) = fill_slabs(&loops, Rule::EvenOdd, usize::MAX, MAX_CROSSING_CUTS, MAX_FILL_VISITS, low);
        assert!(whole && fell_back.len() > all.len(), "{} points against {}", fell_back.len(), all.len());
        assert_fills(&loops, &fell_back, 211);
    }

    /// A pair of edges bounding the region over many slabs is one trapezoid: a rectangle beside a
    /// staircase that cuts the slabs at a hundred heights is still two triangles, and so is one
    /// right next to it that does not touch it.
    #[test]
    fn a_pair_of_edges_is_one_trapezoid_over_its_slabs() {
        let rect = |x0: f64, x1: f64| vec![Vec2::new(x0, 0.0), Vec2::new(x1, 0.0), Vec2::new(x1, 100.0), Vec2::new(x0, 100.0)];
        let mut stairs = vec![Vec2::new(20.0, 0.0)];
        stairs.extend((0..100).flat_map(|k| [Vec2::new(f64::from(21 + k), f64::from(k)), Vec2::new(f64::from(21 + k), f64::from(k + 1))]));
        stairs.push(Vec2::new(20.0, 100.0));
        let loops = [rect(0.0, 10.0), rect(10.0 + 1e-9, 12.0), stairs];
        let tris = triangulate_evenodd(&loops);
        let within = |x0: f64, x1: f64| tris.as_chunks::<3>().0.iter().filter(|t| t.iter().all(|p| p.x >= x0 && p.x <= x1)).count();
        assert_eq!((within(0.0, 10.0), within(10.0 + 1e-9, 12.0)), (2, 2));
        assert_fills(&loops, &tris, 97);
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
