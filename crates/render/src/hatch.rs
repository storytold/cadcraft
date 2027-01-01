//! Hatch drawing: island detection picks the boundary loops that take part, then a solid,
//! gradient or background fill (even-odd triangles) and the pattern lines (each pattern line
//! family swept across the boundary, even-odd clipped, then dashed).
//!
//! On-screen builds get a level of detail (`Options::min_dash` > 0 is two pixels, `Options::view`
//! the area being looked at): a pattern whose lines run together on screen is drawn as a solid
//! fill of its boundary ([`reads_solid`]), a dash or dot repeat under two pixels as a continuous
//! line (as linetypes already are), and nothing is generated outside the view. Plots and exports
//! pass `min_dash = 0` and `view = None` and get every line, except that a PDF window plot passes
//! the window, so only its area's hatch is generated; a pick of an object that fits the
//! hit-geometry cache gets every line too, while a pick on a block reference too large to keep
//! passes a `view` of its aperture (`build_entities_near`) and `min_dash = 0`.

use super::{Builder, Ctx, Ink, ink, max_scale};
use cadcraft_color::{Color, Rgb};
use cadcraft_doc::library::{PatternLine, effective_hatch_pattern_scale, pattern_for};
use cadcraft_doc::{Drawing, Entity, Gradient, Hatch};
use cadcraft_geom::{Bounds2, PolyVertex, Polyline, Vec2, point_in_polygon};
use std::sync::atomic::{AtomicBool, Ordering};

/// Draw a hatch entity: `rgb` is its resolved colour, `tol` the chord tolerance.
/// Whether a build's cancel flag has been set.
fn is_set(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

pub(super) fn draw(b: &mut Builder, ctx: &Ctx, e: &Entity, h: &Hatch, rgb: Ink, lw: f32, tol: f64) {
    // Gradient and background colours given ByLayer follow the hatch's own layer.
    let layer = if e.common.layer == "0" { ctx.block_layer.as_deref().unwrap_or("0") } else { e.common.layer.as_str() };
    let layer_color = ctx.layer_color(layer).unwrap_or(Color::Index(7));
    // Level of detail: a pixel in the hatch's own units, along its most stretched axis (so lines
    // that show apart in any direction are never merged); 0 = full detail.
    let stretch = max_scale(&ctx.xf);
    let px = if stretch > 1e-12 { b.opts.min_dash / 2.0 / stretch } else { 0.0 };
    let dense = b.opts.fill && reads_solid(ctx.d, h, px);
    let solid = h.solid || h.pattern.eq_ignore_ascii_case("SOLID") || h.gradient.is_some() || dense;
    let (loops, region, coarser) = drawn_region(h, tol, b.opts.coarser_hatches, b.opts.fill && (solid || h.background.is_some()));
    let tris = region.map(|(tris, whole)| {
        b.list.truncated |= !whole;
        b.list.left_out |= !whole;
        tris
    });
    if solid {
        if let Some(tris) = tris {
            match &h.gradient {
                Some(g) => gradient(b, ctx, g, layer_color, &tris),
                None => b.tris(ctx, rgb, &tris),
            }
        }
        return;
    }
    // The area being looked at, in the hatch's units (all of it where that can't be told).
    let view = b.opts.view.and_then(|v| {
        crate::window_before(&ctx.xf, &v).or_else(|| {
            // Of a very distorted block, without the allowance for rounding.
            let inv = ctx.xf.inverse()?;
            let corners = v.corners().map(|p| inv.apply(p));
            corners.iter().all(|p| p.is_finite()).then(|| Bounds2::from_points(corners))
        })
    });
    // A plot keeps the whole-hatch line bound even when a view limits the sweep; the higher
    // view bound is for on-screen builds, where the view's pixel size bounds the lines.
    let cancel = b.opts.cancel.clone();
    let (lines, resampled) =
        drawn_lines(h, &loops, tol, coarser, |loops| pattern_lines_until(ctx.d, h, loops, px, view.as_ref(), !b.plotting, cancel.as_deref()));
    // The background goes under the lines, over the same boundary as theirs.
    if let (Some(bg), Some(mut tris)) = (h.background, tris) {
        if let Some(loops) = resampled {
            let (again, whole) = super::fill::triangulate_evenodd_whole(&loops);
            b.list.truncated |= !whole;
            b.list.left_out |= !whole;
            tris = again;
        }
        b.tris(ctx, ink(bg, layer_color, ctx.block_color), &tris);
    }
    for seg in lines {
        if seg.len() == 1 {
            if let Some(p) = seg.first() {
                b.point(ctx, rgb, *p);
            }
        } else {
            b.polyline(ctx, rgb, lw, &seg);
        }
    }
}

/// The loops of `h` as [`fill_loops`] gives them and, with `fill`, the triangles of their region and
/// whether those cover it all. While the loops are too many to fill whole, or to test for the islands
/// the style leaves out, the arcs are sampled again, `coarser` times flatter in turn: slightly flatter
/// arcs are better than a missing fill. Last, the steps of `coarser` left for [`drawn_lines`]: none
/// where no arc could be flatter.
fn drawn_region<'a>(h: &Hatch, tol: f64, coarser: &'a [f64], fill: bool) -> (Vec<Vec<Vec2>>, Option<(Vec<Vec2>, bool)>, &'a [f64]) {
    let sampled = |tol: f64| {
        let (loops, styled) = styled_loops(h, tol);
        let loops: Vec<Vec<Vec2>> = loops.into_iter().map(|(_, l)| l).collect();
        let region = fill.then(|| super::fill::triangulate_evenodd_whole(&loops));
        let fits = styled && region.as_ref().is_none_or(|(_, whole)| *whole);
        (fits, loops, region)
    };
    let (mut fits, mut loops, mut region) = sampled(tol);
    let curved = h.loops.iter().flat_map(|l| &l.vertices).any(|v| v.bulge != 0.0);
    let mut left = if curved { coarser } else { &[] };
    while let (false, [factor, rest @ ..]) = (fits, left) {
        (fits, loops, region) = sampled(tol * factor);
        left = rest;
    }
    (loops, region, left)
}

/// The pattern lines `lines` makes over `loops`. While it runs out of work before the last of them,
/// the arcs are sampled again, `coarser` times flatter in turn, and all the lines made anew: slightly
/// flatter arcs are better than missing lines. A try is not taken when it has no lines, none of a
/// family that had some (a limit can reject a whole family), or fewer lines and ran out as well. Also
/// the loops the lines were made over, when those are not `loops`.
fn drawn_lines(
    h: &Hatch,
    loops: &[Vec<Vec2>],
    tol: f64,
    coarser: &[f64],
    lines: impl Fn(&[Vec<Vec2>]) -> PatternRuns,
) -> (Vec<Vec<Vec2>>, Option<Vec<Vec<Vec2>>>) {
    let mut out = lines(loops);
    let mut resampled = None;
    for factor in coarser {
        if !out.ran_out {
            break;
        }
        let loops = fill_loops(h, tol * factor);
        let again = lines(&loops);
        // Flatter arcs can reach a little further, and a family then pass the limit on its lines. A
        // try that wasn't cut short can have fewer lines: those that only graze an arc are gone.
        if !again.runs.is_empty() && (!again.ran_out || again.runs.len() >= out.runs.len()) && again.has_families_of(&out) {
            (out, resampled) = (again, Some(loops));
        }
    }
    (out.runs, resampled)
}

/// Loop count × vertex count up to which islands are always told apart. Past it a caller either keeps
/// all the loops (odd parity) or gives a limit on the work really done ([`MAX_DRAWN_ISLAND_WORK`]).
const MAX_ISLAND_WORK: usize = 20_000_000;

/// Vertices and extents that telling the islands of a larger drawn hatch apart may visit; past it all
/// loops are kept. It covers ranking the loops of nearly every hatch that is not too large to fill.
const MAX_DRAWN_ISLAND_WORK: u64 = 100_000_000;

/// True when two polygons have the same vertices (ignoring cyclic shift and winding order).
fn same_polygon(a: &[Vec2], b: &[Vec2]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let n = a.len();
    if n == 0 {
        return true;
    }
    let near = |p1: Vec2, p2: Vec2| p1.near(p2, 1e-4);
    (0..n).any(|k| (0..n).all(|i| near(a[i], b[(i + k) % n]))) || (0..n).any(|k| (0..n).all(|i| near(a[i], b[(k + n - (i % n)) % n])))
}

/// Remove degenerate and duplicate boundary loops within a shared comparison budget.
/// Retain remaining loops without further comparisons once the budget is exhausted.
#[cfg(test)]
fn dedup_polygons(loops: &mut Vec<Vec<Vec2>>) {
    let roled: Vec<(usize, bool, Vec<Vec2>)> = loops.drain(..).enumerate().map(|(i, l)| (i, true, l)).collect();
    *loops = dedup_roles(roled).into_iter().map(|(_, _, l)| l).collect();
}

/// [`dedup_polygons`] with each loop's role (outer, or island) and index: a loop the same as one
/// kept in the same role is a duplicate and goes (a file can repeat a loop); one the same as a
/// kept loop in the other role cancels it, both going, as they do under the odd-parity fill (one
/// pick's outer loop that is another's island: a pick inside a circle and one around it fill the
/// circle too).
fn dedup_roles(loops: Vec<(usize, bool, Vec<Vec2>)>) -> Vec<(usize, bool, Vec<Vec2>)> {
    // `same_polygon` is O(n²) in a polygon's vertex count (every cyclic alignment, both windings),
    // and each loop is compared with the loops kept so far, so adversarial boundary geometry could
    // force quadratic-on-quadratic work. Only loops that could match are looked at (same role, or
    // the other one, and the same vertex count, found by key), every vertex comparison is charged
    // against a shared budget, and once it is spent no more loops are looked at: the rest are kept
    // as they are (CWE-407).
    let mut budget: u64 = MAX_DEDUP_COMPARISONS;
    // First a repeat within its role goes: the first of each boundary per role is kept.
    let mut unique: Vec<(usize, bool, Vec<Vec2>)> = Vec::with_capacity(loops.len());
    let mut by_shape: std::collections::HashMap<(bool, usize), Vec<usize>> = std::collections::HashMap::new();
    for (i, outer, l) in loops {
        if l.len() < 3 {
            continue;
        }
        let key = (outer, l.len());
        let mut repeat = false;
        for &k in by_shape.get(&key).map_or(&[][..], Vec::as_slice) {
            let Some((_, _, u)) = unique.get(k) else { continue };
            if !charge(&mut budget, u.len(), l.len()) {
                break;
            }
            if same_polygon(u, &l) {
                repeat = true;
                break;
            }
        }
        if !repeat {
            by_shape.entry(key).or_default().push(unique.len());
            unique.push((i, outer, l));
        }
    }
    // Then an outer loop and an island that are the same boundary cancel, whatever their order.
    let mut slots: Vec<Option<(usize, bool, Vec<Vec2>)>> = Vec::with_capacity(unique.len());
    let mut open: std::collections::HashMap<(bool, usize), Vec<usize>> = std::collections::HashMap::new();
    for (i, outer, l) in unique {
        let twin_key = (!outer, l.len());
        let mut twin = None;
        for (at, &k) in open.get(&twin_key).map_or(&[][..], Vec::as_slice).iter().enumerate() {
            let Some(Some((_, _, u))) = slots.get(k) else { continue };
            if !charge(&mut budget, u.len(), l.len()) {
                break;
            }
            if same_polygon(u, &l) {
                twin = Some((at, k));
                break;
            }
        }
        match twin {
            Some((at, k)) => {
                if let Some(slot) = slots.get_mut(k) {
                    *slot = None;
                }
                if let Some(ks) = open.get_mut(&twin_key) {
                    ks.remove(at);
                }
            }
            None => {
                open.entry((outer, l.len())).or_default().push(slots.len());
                slots.push(Some((i, outer, l)));
            }
        }
    }
    slots.into_iter().flatten().collect()
}

/// Charge a `same_polygon` call between loops of `a` and `b` vertices (about 2·a·b comparisons)
/// against `budget`: false, with the budget spent, when it would overrun.
fn charge(budget: &mut u64, a: usize, b: usize) -> bool {
    let cost = 2u64.saturating_mul((a as u64).saturating_mul(b as u64));
    match budget.checked_sub(cost) {
        Some(left) if *budget > 0 => {
            *budget = left;
            true
        }
        _ => {
            *budget = 0;
            false
        }
    }
}

/// Vertex comparisons `dedup_polygons` may perform before it stops deduplicating.
const MAX_DEDUP_COMPARISONS: u64 = 50_000_000;

/// The tessellated boundary loops that take part in the fill under the hatch's island
/// detection style (DXF group 75), filled with odd parity: 0 normal keeps every loop (islands
/// within islands alternate), 1 outer keeps the outermost loops and their first islands, 2
/// ignore keeps only the outermost loops. Nesting depth = how many other loops enclose a loop.
pub fn fill_loops(h: &Hatch, tol: f64) -> Vec<Vec<Vec2>> {
    fill_loop_indices(h, tol).into_iter().map(|(_, l)| l).collect()
}

/// [`fill_loops`] with the index in `h.loops` of each loop kept (AREA measures those exactly).
pub fn fill_loop_indices(h: &Hatch, tol: f64) -> Vec<(usize, Vec<Vec2>)> {
    styled_loops(h, tol).0
}

/// [`fill_loop_indices`], and whether the island style was applied: false when the loops are too many
/// to test (`MAX_DRAWN_ISLAND_WORK`), and all are kept.
pub fn styled_loops(h: &Hatch, tol: f64) -> (Vec<(usize, Vec<Vec2>)>, bool) {
    let (loops, styled, _) = styled_loops_within(h, tol, true, MAX_DRAWN_ISLAND_WORK);
    (loops, styled)
}

/// As in [`styled_loops`] but only up to `MAX_ISLAND_WORK`, also reporting whether the unique
/// boundaries exhausted the shared point budget and later arcs may have become chords. If keep_spent
/// is false, return no loops on exhaustion so a retry skips classification.
pub fn styled_loops_with_budget(h: &Hatch, tol: f64, keep_spent: bool) -> (Vec<(usize, Vec<Vec2>)>, bool, bool) {
    styled_loops_within(h, tol, keep_spent, 0)
}

/// [`styled_loops_with_budget`], with the work larger hatches may take (see [`apply_style`]).
fn styled_loops_within(h: &Hatch, tol: f64, keep_spent: bool, larger_work: u64) -> (Vec<(usize, Vec<Vec2>)>, bool, bool) {
    // One point budget for all the loops: many short arcs across loops must not add up unbounded.
    let mut budget = cadcraft_geom::MAX_TESSELLATED_POINTS;
    let mut spent = false;
    let roled = sample_loops(h, |p| {
        let (pts, refused) = p.tessellate_within_noted(tol, &mut budget);
        spent |= refused;
        Some(pts)
    })
    .unwrap_or_default();
    if spent && !keep_spent {
        return (Vec::new(), false, true);
    }
    let (loops, styled) = apply_style(h, roled, larger_work);
    (loops, styled, spent)
}

/// Apply the same deduplication and island-style rules as [`styled_loops`] for area measurement.
/// Return `None` if the curves cannot be sampled without flattening arcs to chords.
pub fn styled_loops_preserving_arcs(h: &Hatch, tol: f64) -> Option<(Vec<(usize, Vec<Vec2>)>, bool)> {
    let mut budget = cadcraft_geom::MAX_TESSELLATED_POINTS;
    let roled = sample_loops(h, |p| p.tessellate_preserving_arcs(tol, &mut budget))?;
    Some(apply_style(h, roled, 0))
}

fn sample_loops(h: &Hatch, mut sample: impl FnMut(Polyline) -> Option<Vec<Vec2>>) -> Option<Vec<(usize, bool, Vec<Vec2>)>> {
    use std::collections::hash_map::Entry;

    // Exact copies share their samples even if `dedup_roles` runs out of comparisons.
    // Keep each role so an outer loop can still cancel a matching island.
    let mut tessellated = std::collections::HashMap::new();
    let mut roled = Vec::new();
    for (i, l) in h.loops.iter().enumerate() {
        let (pts, [island, outer]) = match tessellated.entry(canonical_key(&l.vertices)) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert((sample(Polyline { vertices: l.vertices.clone(), closed: true })?, [false; 2])),
        };
        let seen = if l.outer { outer } else { island };
        if !std::mem::replace(seen, true) {
            roled.push((i, l.outer, pts.clone()));
        }
    }
    Some(roled)
}

/// The loops the island style keeps, and whether it was applied. Past `MAX_ISLAND_WORK` it is when that
/// takes at most `larger_work`.
fn apply_style(h: &Hatch, roled: Vec<(usize, bool, Vec<Vec2>)>, larger_work: u64) -> (Vec<(usize, Vec<Vec2>)>, bool) {
    let loops: Vec<(usize, Vec<Vec2>)> = dedup_roles(roled).into_iter().map(|(i, _, l)| (i, l)).collect();
    let max_depth = match h.style {
        1 => 1,
        2 => 0,
        _ => return (loops, true),
    };
    let verts: usize = loops.iter().map(|(_, l)| l.len()).sum();
    let work = if loops.len().saturating_mul(verts) > MAX_ISLAND_WORK { larger_work } else { u64::MAX };
    let depths = depths_up_to(&loops.iter().map(|(_, l)| l.as_slice()).collect::<Vec<_>>(), max_depth + 1, work);
    let Some(depths) = depths else { return (loops, false) };
    (loops.into_iter().zip(depths).filter(|(_, depth)| *depth <= max_depth).map(|(l, _)| l).collect(), true)
}

/// Start index of the least rotation of `s` (two-pointer scan, O(n)).
fn least_rotation(s: &[[u64; 3]]) -> usize {
    let n = s.len();
    let (mut i, mut j, mut k) = (0, 1, 0);
    while i < n && j < n && k < n {
        let (a, b) = (s.get((i + k) % n), s.get((j + k) % n));
        if a == b {
            k += 1;
            continue;
        }
        if a > b {
            i += k + 1;
        } else {
            j += k + 1;
        }
        if i == j {
            j += 1;
        }
        k = 0;
    }
    i.min(j)
}

/// A key equal for loops that are the same boundary starting at another vertex or wound the other way
/// (reversing moves each bulge to the other end of its edge and negates it). Exact bits only; the
/// tolerance-based `dedup_polygons` still catches near matches.
fn canonical_key(v: &[PolyVertex]) -> Vec<[u64; 3]> {
    let bits = |x: f64| (x + 0.0).to_bits(); // -0.0 and 0.0 match
    let n = v.len();
    let fwd: Vec<[u64; 3]> = v.iter().map(|q| [bits(q.p.x), bits(q.p.y), bits(q.bulge)]).collect();
    let rev: Vec<[u64; 3]> = (0..n)
        .map(|j| {
            let i = n - 1 - j;
            let edge = v.get((i + n - 1) % n).map_or(0.0, |q| -q.bulge);
            v.get(i).map_or([0; 3], |q| [bits(q.p.x), bits(q.p.y), bits(edge)])
        })
        .collect();
    let rotated = |s: &[[u64; 3]]| {
        let k = least_rotation(s);
        s.iter().cycle().skip(k).take(s.len()).copied().collect::<Vec<_>>()
    };
    rotated(&fwd).min(rotated(&rev))
}

/// How many of the other loops enclose each loop. A loop is enclosed by a larger one that holds a
/// point well inside it: loops may share an edge, so a point on the boundary can read as on either
/// side, and a point just inside an outer loop's edge can be in an island drawn against that edge.
/// Of two loops that fill the same area the first counts as the larger. Each loop is tested about its
/// own first vertex: far from the world origin the point inside it could round onto an edge. A hatch
/// can have thousands of islands side by side, so the extents are compared before the loops.
pub fn nesting_depths(loops: &[&[Vec2]]) -> Vec<usize> {
    depths_up_to(loops, usize::MAX, u64::MAX).unwrap_or_default()
}

/// [`nesting_depths`], where a loop enclosed by more than `most` others counts as enclosed by `most`.
/// The largest loops are tried first, so an outline around many islands is found at once. `None` when it
/// would visit more than `work` vertices and extents.
fn depths_up_to(loops: &[&[Vec2]], most: usize, mut work: u64) -> Option<Vec<usize>> {
    // What `filled_area` and `interior_point` visit at most.
    let ranking = loops.iter().map(|l| {
        let slabs = if l.len() > MAX_SLAB_VERTICES { 1 } else { 2 * l.len() };
        l.len().saturating_mul(slabs + 3 * MAX_PROBE_HEIGHTS) as u64
    });
    work = work.checked_sub(ranking.fold(0, u64::saturating_add))?;
    let mut ranked: Vec<(usize, &[Vec2], f64, Bounds2)> =
        loops.iter().enumerate().map(|(i, l)| (i, *l, filled_area(l), Bounds2::from_points(l.iter().copied()))).collect();
    // A stable sort: of equal areas the first stays the larger.
    ranked.sort_by(|(_, _, a, _), (_, _, b, _)| b.total_cmp(a));
    let mut depths = vec![0; loops.len()];
    let mut local: Vec<Vec2> = Vec::new();
    let set_local = |local: &mut Vec<Vec2>, o: &[Vec2], origin: Vec2| {
        local.clear();
        local.extend(o.iter().map(|q| *q - origin));
    };
    for (rank, (i, l, _, _)) in ranked.iter().enumerate() {
        let Some(&origin) = l.first() else { continue };
        set_local(&mut local, l, origin);
        let Some(p) = interior_point(&local) else { continue };
        let mut depth = 0;
        for (_, larger, _, b) in ranked.iter().take(rank) {
            if depth == most {
                break;
            }
            work = work.checked_sub(1)?;
            // Taken about the same origin as the loops, so that both round alike.
            if !(Bounds2 { min: b.min - origin, max: b.max - origin }).contains(p) {
                continue;
            }
            work = work.checked_sub(larger.len() as u64)?;
            set_local(&mut local, larger, origin);
            if point_in_polygon(&local, p) {
                depth += 1;
            }
        }
        if let Some(d) = depths.get_mut(*i) {
            *d = depth;
        }
    }
    Some(depths)
}

/// Vertices up to which a loop's filled area is added up slab by slab, which takes a pass over the
/// loop for each of them.
const MAX_SLAB_VERTICES: usize = 256;

/// The area a loop fills, to rank loops by. The net area is that for a loop that doesn't cross
/// itself, but the lobes of one that does cancel out in it. So the widths inside the loop are added
/// up between each two neighbouring vertex heights, a quarter of the way in from both: exact unless
/// edges cross in between, and then still not cancelled. A longer loop goes by its net area.
fn filled_area(l: &[Vec2]) -> f64 {
    let Some(&origin) = l.first() else { return 0.0 };
    if l.len() > MAX_SLAB_VERTICES {
        return cadcraft_geom::shoelace(l).abs();
    }
    let l: Vec<Vec2> = l.iter().map(|p| *p - origin).collect();
    let width = |y: f64| crossings(std::slice::from_ref(&l), y).as_chunks::<2>().0.iter().map(|[x0, x1]| x1 - x0).sum::<f64>();
    let mut ys: Vec<f64> = l.iter().map(|p| p.y).collect();
    ys.sort_by(f64::total_cmp);
    ys.dedup();
    ys.windows(2).map(|w| (w[1] - w[0], w[0])).map(|(gap, lo)| gap * 0.5 * (width(lo + gap * 0.25) + width(lo + gap * 0.75))).sum()
}

/// Heights tried for a point inside a loop, so that a loop of many vertices stays cheap.
const MAX_PROBE_HEIGHTS: usize = 32;

/// A point inside a loop and away from its edges: the middle of the widest part of the loop on a
/// horizontal line halfway between two neighbouring vertex heights (a quarter and three quarters of
/// the way up when the loop has no width halfway, as where it crosses itself). Of the largest gaps between
/// heights, the one with the most room both ways is taken: a spike that runs out and back along one
/// line can be the tallest part of a loop, and has no inside. The loop is given about a point of its
/// own, so that the middles don't round onto an edge.
fn interior_point(l: &[Vec2]) -> Option<Vec2> {
    let mut ys: Vec<f64> = l.iter().map(|p| p.y).collect();
    ys.sort_by(f64::total_cmp);
    let mut gaps: Vec<(f64, f64)> = ys.iter().zip(ys.iter().skip(1)).map(|(lo, hi)| (hi - lo, *lo)).collect();
    gaps.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    let mut best: Option<(f64, Vec2)> = None;
    for (gap, lo) in gaps.into_iter().take(MAX_PROBE_HEIGHTS) {
        let room = best.map_or(0.0, |(r, _)| r);
        // The gaps left are no larger, so none can have more room.
        if gap <= room {
            break;
        }
        // Where the loop crosses itself in the middle of the gap its lobes can meet there and have no
        // width, so a quarter and three quarters of the way up are tried before the next gap.
        for fraction in [0.5, 0.25, 0.75] {
            let y = lo + gap * fraction;
            let mut xs: Vec<f64> = l
                .iter()
                .zip(l.iter().cycle().skip(1))
                .filter(|(a, b)| (a.y > y) != (b.y > y))
                .map(|(a, b)| a.x + (b.x - a.x) * ((y - a.y) / (b.y - a.y)))
                .collect();
            xs.sort_by(f64::total_cmp);
            let widest = xs.iter().step_by(2).zip(xs.iter().skip(1).step_by(2)).max_by(|(a, b), (c, d)| (*b - *a).total_cmp(&(*d - *c)));
            let Some((x0, x1)) = widest else { continue };
            let p = Vec2::new(x0 + (x1 - x0) * 0.5, y);
            if *x0 < p.x && p.x < *x1 && p.is_finite() {
                if gap.min(x1 - x0) > room {
                    best = Some((gap.min(x1 - x0), p));
                }
                break;
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Colour steps a gradient is drawn with (one display-list primitive each).
const GRADIENT_LEVELS: usize = 64;
/// Gradient triangles are split until no edge is longer than the larger extent over this.
const GRADIENT_CELLS: f64 = 64.0;
/// Upper bound on the triangles of one gradient fill.
const MAX_GRADIENT_TRIS: usize = 200_000;

/// A two-colour gradient over the fill triangles `tris`: a base fill in the middle colour (it
/// hides seams between steps), then the triangles split into small pieces, each drawn in the
/// colour step of the gradient value at its centroid.
fn gradient(b: &mut Builder, ctx: &Ctx, g: &Gradient, layer: Color, tris: &[Vec2]) {
    let c1 = ink(g.color1, layer, ctx.block_color);
    let c2 = ink(g.color2, layer, ctx.block_color);
    // Both ends the same colour: every step would be that colour, so one plain fill draws the
    // same picture without splitting the triangles into up to GRADIENT_LEVELS steps.
    if c1 == c2 {
        b.tris(ctx, c1, tris);
        return;
    }
    b.tris(ctx, mix(c1, c2, 0.5), tris);
    let Some(field) = Field::new(g, tris) else { return };
    let mut steps: Vec<Vec<Vec2>> = vec![Vec::new(); GRADIENT_LEVELS];
    let max2 = field.cell * field.cell;
    let mut stack: Vec<[Vec2; 3]> = tris.as_chunks::<3>().0.to_vec();
    let mut drawn = 0usize;
    while let Some([a, bb, c]) = stack.pop() {
        // Split the longest edge while the budget allows.
        let edges = [(a, bb, c), (bb, c, a), (c, a, bb)];
        let (p, q, r) = edges.into_iter().max_by(|x, y| (x.0 - x.1).len2().total_cmp(&(y.0 - y.1).len2())).unwrap_or((a, bb, c));
        if (p - q).len2() > max2 && drawn + stack.len() + 2 <= MAX_GRADIENT_TRIS {
            let m = (p + q) * 0.5;
            stack.push([p, m, r]);
            stack.push([m, q, r]);
            continue;
        }
        let t = field.value((a + bb + c) / 3.0);
        let k = (t * (GRADIENT_LEVELS - 1) as f64).round() as usize;
        if let Some(s) = steps.get_mut(k.min(GRADIENT_LEVELS - 1)) {
            s.extend_from_slice(&[a, bb, c]);
        }
        drawn += 1;
    }
    for (k, s) in steps.iter().enumerate() {
        b.tris(ctx, mix(c1, c2, k as f64 / (GRADIENT_LEVELS - 1) as f64), s);
    }
}

/// `a` blended towards `b` by `t`; colour 7 only when both ends are.
fn mix(a: Ink, b: Ink, t: f64) -> Ink {
    let l = |x: u8, y: u8| (f64::from(x) + (f64::from(y) - f64::from(x)) * t).round().clamp(0.0, 255.0) as u8;
    // The plot style follows the nearer end's colour.
    let aci = if t < 0.5 { a.aci } else { b.aci };
    Ink { rgb: Rgb(l(a.rgb.0, b.rgb.0), l(a.rgb.1, b.rgb.1), l(a.rgb.2, b.rgb.2)), aci7: a.aci7 && b.aci7, aci }
}

/// Gradient shapes by name (the `INV` forms swap the two colours).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    /// Colour 1 to colour 2 along the gradient direction.
    Linear,
    /// Colour 1 at both sides, colour 2 along the middle.
    Cylinder,
    /// Like linear but bending quickly towards colour 2.
    Curved,
    /// Colour 2 at the centre, colour 1 from the farthest side outwards.
    Spherical,
    /// Like spherical, centred on the bottom edge (in the gradient direction's frame).
    Hemispherical,
}

/// The gradient value (0 = colour 1, 1 = colour 2) over the fill, in a frame whose x axis is
/// the gradient direction.
struct Field {
    shape: Shape,
    inverted: bool,
    dir: Vec2,
    /// Fill bounds in the gradient frame.
    bb: Bounds2,
    /// Centre in the gradient frame (moved up and back when the gradient isn't centred).
    centre: Vec2,
    /// Radius at which a radial gradient reaches colour 1: the centre's distance to the farthest
    /// side of `bb` (the corners beyond it are colour 1).
    reach: f64,
    /// Largest edge length of the pieces drawn.
    cell: f64,
}

impl Field {
    fn new(g: &Gradient, tris: &[Vec2]) -> Option<Field> {
        let name = g.name.trim().to_ascii_uppercase();
        let (inverted, base) = match name.strip_prefix("INV") {
            Some(rest) => (true, rest),
            None => (false, name.as_str()),
        };
        let shape = match base {
            "CYLINDER" => Shape::Cylinder,
            "CURVED" => Shape::Curved,
            "SPHERICAL" => Shape::Spherical,
            "HEMISPHERICAL" => Shape::Hemispherical,
            _ => Shape::Linear,
        };
        let angle = if g.angle.is_finite() { g.angle } else { 0.0 };
        let dir = Vec2::new(angle.cos(), angle.sin());
        let bb = Bounds2::from_points(tris.iter().filter(|p| p.is_finite()).map(|p| Vec2::new(p.dot(dir), p.dot(dir.perp()))));
        let size = bb.width().max(bb.height());
        if bb.is_empty() || !(size.is_finite() && size > 1e-12) {
            return None;
        }
        let (fx, fy) = if g.centered { (0.5, 0.5) } else { (0.3, 0.7) };
        let mut centre = Vec2::new(bb.min.x + bb.width() * fx, bb.min.y + bb.height() * fy);
        if shape == Shape::Hemispherical {
            centre.y = bb.min.y;
        }
        let reach = [centre.x - bb.min.x, bb.max.x - centre.x, centre.y - bb.min.y, bb.max.y - centre.y].into_iter().fold(0.0, f64::max).max(1e-12);
        Some(Field { shape, inverted, dir, bb, centre, reach, cell: size / GRADIENT_CELLS })
    }

    /// The value at world point `p`, in 0..=1.
    fn value(&self, p: Vec2) -> f64 {
        let q = Vec2::new(p.dot(self.dir), p.dot(self.dir.perp()));
        // Position along the direction, 0..1, with the centre mapped to 0.5.
        let along = || {
            let (lo, c, hi) = (self.bb.min.x, self.centre.x, self.bb.max.x);
            if q.x < c { 0.5 * (q.x - lo) / (c - lo).max(1e-12) } else { 0.5 + 0.5 * (q.x - c) / (hi - c).max(1e-12) }
        };
        let t = match self.shape {
            Shape::Linear => along(),
            Shape::Cylinder => 1.0 - (along() - 0.5).abs() * 2.0,
            Shape::Curved => 1.0 - (1.0 - along().clamp(0.0, 1.0)).powi(2),
            Shape::Spherical | Shape::Hemispherical => 1.0 - q.dist(self.centre) / self.reach,
        };
        let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
        if self.inverted { 1.0 - t } else { t }
    }
}

/// Upper bound on the line families drawn from a pattern definition read from a file.
const MAX_PATTERN_LINES: usize = 1024;
/// Upper bound on the runs of one hatch (AutoCAD's HPMAXLINES default), checked as runs are made
/// (a hostile or mis-scaled pattern can't exhaust memory). A view-limited build makes at most the
/// runs of a full build, so it never leaves out runs that a full build draws.
const MAX_RUNS: usize = 1_000_000;
/// Shared budget on dash-processing steps across all of a hatch's families and spans, counted
/// independently of emitted geometry so gap-only patterns cannot spin without bound (CWE-400).
const MAX_HATCH_WORK: u64 = 50_000_000;
/// Upper bound on the lines one family sweeps over the whole hatch; past it the family is left
/// out (a full-detail build of a pattern far too fine for its area).
const MAX_FAMILY_LINES: i64 = 20_000;
/// The same bound when the sweep is limited to a view: the count then follows the view's size
/// on screen, and lines closer than a pixel already read as solid, so only very large displays
/// come near it.
const MAX_VIEW_FAMILY_LINES: i64 = 100_000;
/// Line families closer than this on screen (pixels) run together: the hatch reads as solid.
pub const SOLID_SPACING_PX: f64 = 1.0;
/// Average marks per pixel from which a pattern reads as solid (scattered marks leave about
/// e^-2 ≈ 14% of the pixels empty there).
pub const SOLID_COVERAGE: f64 = 2.0;

/// The line families a hatch draws with: the lines its file defined (as its author's CAD drew
/// them), else the library's pattern of that name as drawn in `d`, else ANSI31.
fn lines_of(d: &Drawing, h: &Hatch) -> Vec<PatternLine> {
    if h.pattern_lines.is_empty() {
        pattern_for(d, &h.pattern).or_else(|| pattern_for(d, "ANSI31")).map(|p| p.lines).unwrap_or_default()
    } else {
        h.pattern_lines.iter().take(MAX_PATTERN_LINES).cloned().collect()
    }
}

/// True when, at `px` hatch units per pixel, the pattern covers its area on screen, so drawing
/// it line by line would fill (nearly) every pixel anyway. Each line, dash or dot is drawn at
/// least a pixel wide, so that is the case when
/// - some line family has its lines closer than [`SOLID_SPACING_PX`] and no gap along them a
///   pixel or longer (continuous lines, or a repeat that reads as a continuous line), or
/// - the families together put on average [`SOLID_COVERAGE`] or more marks on every pixel
///   (dense dot or dash patterns made of several families).
///
/// A sparse dot or dash pattern keeps its look. `px <= 0` (full detail) is never solid.
pub fn reads_solid(d: &Drawing, h: &Hatch, px: f64) -> bool {
    if !(px.is_finite() && px > 0.0) {
        return false;
    }
    let scale = effective_hatch_pattern_scale(h.scale);
    let mut coverage = 0.0;
    for f in lines_of(d, h) {
        let spacing = (f.delta.1 * scale).abs();
        if !(spacing.is_finite() && spacing > 0.0) {
            continue;
        }
        let pat_len: f64 = f.dashes.iter().map(|d| (d * scale).abs()).sum();
        // The share of a line inked on screen (a dash or dot is at least a pixel long there).
        let ink: f64 = f.dashes.iter().filter(|d| **d >= 0.0).map(|d| (d * scale).max(px)).sum();
        let inked = if f.dashes.is_empty() || (ink > 0.0 && pat_len < 2.0 * px) {
            1.0
        } else if pat_len > 0.0 {
            (ink / pat_len).min(1.0)
        } else {
            0.0
        };
        let gap = f.dashes.iter().filter(|d| **d < 0.0).map(|d| (d * scale).abs()).fold(0.0, f64::max);
        let draws = f.dashes.is_empty() || ink > 0.0;
        if spacing < SOLID_SPACING_PX * px && draws && (inked >= 1.0 || gap < px) {
            return true;
        }
        coverage += inked * px / spacing;
    }
    coverage.is_finite() && coverage >= SOLID_COVERAGE
}

/// Hatch line runs in world coordinates (single-point runs are dots) for the fill `loops`.
/// `px`: a pixel in the hatch's units for the level of detail (a dash or dot repeat under two
/// pixels is one continuous run); 0 = full detail, as plots, exports and picks use. `view`: only
/// the part of the hatch inside it is generated; `None` = all of it.
#[cfg(test)]
pub fn pattern_lines(d: &Drawing, h: &Hatch, loops: &[Vec<Vec2>], px: f64, view: Option<&Bounds2>) -> Vec<Vec<Vec2>> {
    pattern_lines_until(d, h, loops, px, view, true, None).runs
}

/// The pattern lines of one hatch, as far as its limits let them be made.
pub(crate) struct PatternRuns {
    /// The runs in world coordinates.
    pub(crate) runs: Vec<Vec<Vec2>>,
    /// Lines are missing because the work allowance ran out, which loops of fewer vertices could
    /// avoid.
    ran_out: bool,
    /// Whether each line family reached has any runs, in the pattern's order.
    families: Vec<bool>,
}

impl PatternRuns {
    /// Whether every family with runs in `other` has some here too.
    fn has_families_of(&self, other: &PatternRuns) -> bool {
        other.families.iter().enumerate().all(|(i, drawn)| !drawn || self.families.get(i) == Some(&true))
    }
}

/// [`pattern_lines`] that stops early (with what it has) once `cancel` is set: a dense pattern
/// over a large area is where most of a cancelled build's time would go. `view_high_limit` uses
/// the on-screen view bound on lines per family; false keeps the whole-hatch bound for plots.
pub(crate) fn pattern_lines_until(
    d: &Drawing,
    h: &Hatch,
    loops: &[Vec<Vec2>],
    px: f64,
    view: Option<&Bounds2>,
    view_high_limit: bool,
    cancel: Option<&AtomicBool>,
) -> PatternRuns {
    pattern_lines_within(d, h, loops, px, view, view_high_limit, cancel, MAX_RUNS, MAX_HATCH_WORK)
}

/// [`pattern_lines_until`] with the most runs and the dash-work allowance given.
#[allow(clippy::too_many_arguments)]
fn pattern_lines_within(
    d: &Drawing,
    h: &Hatch,
    loops: &[Vec<Vec2>],
    px: f64,
    view: Option<&Bounds2>,
    view_high_limit: bool,
    cancel: Option<&AtomicBool>,
    max_runs: usize,
    work_limit: u64,
) -> PatternRuns {
    let lines = lines_of(d, h);
    let scale = effective_hatch_pattern_scale(h.scale);
    let px = if px.is_finite() && px > 0.0 { px } else { 0.0 };
    let mut out = Vec::new();
    let mut families = Vec::with_capacity(lines.len());
    // Shared work budget across all families and spans, counting dash-processing steps even when
    // they emit no geometry: gap-only families produce no runs, so `out.len()` alone cannot bound
    // their cost (CWE-400).
    let mut work = Work { left: work_limit, ran_out: false };
    for fam in &lines {
        // A family with dashes but no positive (ink) element can never draw: skip it so its gaps
        // are not swept at all.
        if !fam.dashes.is_empty() && !fam.dashes.iter().any(|d| *d >= 0.0) {
            families.push(false);
            continue;
        }
        let ang = fam.angle.to_radians() + h.angle;
        let origin = h.origin + Vec2::new(fam.origin.0, fam.origin.1).rotate(h.angle) * scale;
        let delta = Vec2::new(fam.delta.0, fam.delta.1).rotate(ang) * scale;
        let spacing = (Vec2::new(fam.delta.0, fam.delta.1).y * scale).abs();
        if !spacing.is_finite() || spacing < 1e-9 {
            families.push(false);
            continue;
        }
        let dashes: Vec<f64> = fam.dashes.iter().map(|d| d * scale).collect();
        let before = out.len();
        let sweep = SweepView { px, view, view_high_limit };
        Family { max_runs, origin, ang, delta, spacing, dashes: &dashes }.sweep(loops, sweep, cancel, &mut out, &mut work);
        families.push(out.len() > before);
        if out.len() >= max_runs || is_set(cancel) {
            break;
        }
    }
    PatternRuns { runs: out, ran_out: work.ran_out && !is_set(cancel), families }
}

/// The work allowance of one hatch's lines.
struct Work {
    left: u64,
    /// Something was left out because the allowance didn't cover it.
    ran_out: bool,
}

impl Work {
    /// Whether `n` more units are covered.
    fn covers(&mut self, n: u64) -> bool {
        let covered = n <= self.left;
        self.ran_out |= !covered;
        covered
    }
    /// Spend `n` units, if they are covered.
    fn spend(&mut self, n: u64) -> bool {
        let covered = self.covers(n);
        if covered {
            self.left -= n;
        }
        covered
    }
}

/// Repeats of a pattern across a swatch ([`pattern_swatch`]).
const SWATCH_REPEATS: f64 = 6.0;
/// Most runs a swatch holds.
const MAX_SWATCH_RUNS: usize = 4000;
/// The dash-work allowance of a swatch (a hatch's is [`MAX_HATCH_WORK`]).
const MAX_SWATCH_WORK: u64 = 2_000_000;

/// A preview of a pattern for a pattern picker: the runs of its line families `lines` inside the
/// `side` × `side` square with a corner at the origin, at a scale that shows a few repeats of the
/// pattern. For sparse, staggered tile edges the area per mark sets the preview scale. Empty for a pattern
/// with no lines (SOLID).
pub fn pattern_swatch(lines: &[PatternLine], side: f64) -> Vec<Vec<Vec2>> {
    let estimate = |sparse: bool| {
        lines
            .iter()
            .map(|l| {
                let spacing = l.delta.1.abs();
                let period = l.dashes.iter().map(|d| d.abs()).sum::<f64>();
                if sparse && l.delta.0 != 0. && matches!(l.dashes.as_slice(), [ink, gap] if *ink > 0. && -*gap > 32. * spacing) {
                    (period * spacing).sqrt()
                } else {
                    spacing.max(period)
                }
            })
            .filter(|r| r.is_finite())
            .fold(0.0, f64::max)
    };
    let repeat = estimate(true);
    if !side.is_finite() || side <= 0.0 || repeat < 1e-9 {
        return Vec::new();
    }
    let mut h = Hatch {
        pattern: String::new(),
        solid: false,
        loops: Vec::new(),
        scale: side / (SWATCH_REPEATS * repeat),
        angle: 0.0,
        associative: false,
        style: 0,
        elevation: 0.0,
        gradient: None,
        origin: Vec2::ZERO,
        background: None,
        pattern_lines: lines.to_vec(),
        pixel_size: None,
    };
    let square = vec![Vec2::new(0.0, 0.0), Vec2::new(side, 0.0), Vec2::new(side, side), Vec2::new(0.0, side)];
    // The generator stops at the swatch's own limits, so a compact pattern is never made in full
    // (about a million runs) to keep a few thousand.
    let loops = [square];
    let render = |h: &Hatch| pattern_lines_within(&Drawing::default(), h, &loops, 0.0, None, false, None, MAX_SWATCH_RUNS, MAX_SWATCH_WORK).runs;
    let mut runs = render(&h);
    if runs.is_empty() {
        let full = estimate(false);
        if full > repeat {
            h.scale = side / (SWATCH_REPEATS * full);
            runs = render(&h);
        }
    }
    runs.truncate(MAX_SWATCH_RUNS);
    runs.shrink_to_fit();
    runs
}

/// The view options of one hatch family's sweep: pixel size for level of detail, the optional
/// view window, and whether the view uses the higher on-screen line bound.
#[derive(Clone, Copy)]
struct SweepView<'a> {
    px: f64,
    view: Option<&'a Bounds2>,
    view_high_limit: bool,
}

/// One pattern line family, scaled and placed: parallel lines `spacing` apart through `origin`
/// at angle `ang`, each shifted along itself by `delta`'s along-line part from the last.
struct Family<'a> {
    /// Most runs the hatch may hold in all ([`MAX_RUNS`], less for a swatch).
    max_runs: usize,
    origin: Vec2,
    ang: f64,
    delta: Vec2,
    spacing: f64,
    dashes: &'a [f64],
}

impl Family<'_> {
    /// Into the frame where the family's lines are horizontal.
    fn to_local(&self, p: Vec2) -> Vec2 {
        (p - self.origin).rotate(-self.ang)
    }
    fn to_world(&self, p: Vec2) -> Vec2 {
        self.origin + p.rotate(self.ang)
    }

    /// The range of the lines swept, in this frame: the boundary's extent, cut to the view's
    /// when there is one, and the view's x extent that spans are cut to. Spans are cut to the
    /// view's extent only: they already lie within the boundary, and cutting them to its extent
    /// too would move an end that sits on a boundary corner by a rounding error, so a view
    /// covering the hatch would change its lines. `None` when the view misses the boundary.
    fn lines_range(&self, bb: &Bounds2, view: Option<&Bounds2>) -> Option<(Vec2, Vec2, Option<(f64, f64)>)> {
        let (mut lo, mut hi) = (bb.min, bb.max);
        let mut span_cut = None;
        if let Some(v) = view {
            let vb = Bounds2::from_points(v.corners().iter().map(|p| self.to_local(*p)));
            if vb.is_empty() || !vb.intersects(bb) {
                return None;
            }
            lo = Vec2::new(lo.x.max(vb.min.x), lo.y.max(vb.min.y));
            hi = Vec2::new(hi.x.min(vb.max.x), hi.y.min(vb.max.y));
            span_cut = Some((vb.min.x, vb.max.x));
        }
        Some((lo, hi, span_cut))
    }

    /// Intersect a pattern family with boundary loops, respecting view, output, cancellation, and shared dash-work limits.
    fn sweep(&self, loops: &[Vec<Vec2>], sweep: SweepView<'_>, cancel: Option<&AtomicBool>, out: &mut Vec<Vec<Vec2>>, work: &mut Work) {
        let SweepView { px, view, view_high_limit } = sweep;
        // Transforming the boundary is charged before it is done, at the scanline rate (one unit per 8 vertices).
        let verts: u64 = loops.iter().map(|l| l.len() as u64).sum();
        if !work.spend(verts / 8 + 1) {
            return;
        }
        let local: Vec<Vec<Vec2>> = loops.iter().map(|l| l.iter().map(|p| self.to_local(*p)).collect()).collect();
        let bb = Bounds2::from_points(local.iter().flatten().copied());
        if bb.is_empty() {
            return;
        }
        let Some((lo, hi, span_cut)) = self.lines_range(&bb, view) else { return };
        // Lines are swept at y = k × spacing (spacing = |delta y|). The pattern's n-th line sits at
        // n × delta, so with a negative delta y (as in the AR-CONC and AR-SAND patterns of many
        // drawings) the line at y = k × spacing is n = −k and its dashes shift by −k × delta x.
        // Ignoring the sign moved every other line's dashes and broke the shapes families draw
        // together (triangles, dots).
        let local_delta = self.delta.rotate(-self.ang);
        let shift_per_line = if local_delta.y < 0.0 { -local_delta.x } else { local_delta.x };
        let k0 = (lo.y / self.spacing).floor() as i64;
        let k1 = (hi.y / self.spacing).ceil() as i64;
        let max_lines = if view.is_some() && view_high_limit { MAX_VIEW_FAMILY_LINES } else { MAX_FAMILY_LINES };
        let many_rows = k1.saturating_sub(k0) > max_lines;
        let pat_len: f64 = self.dashes.iter().map(|d| d.abs()).sum();
        // Level of detail: a whole repeat under two pixels reads as a continuous line (when the
        // family draws anything at all).
        let draws = self.dashes.iter().any(|d| *d >= 0.0);
        let solid_line = self.dashes.is_empty() || pat_len < 1e-12 || (px > 0.0 && pat_len < 2.0 * px && draws);
        // Captured tile edges can have many tightly spaced rows, each with a long empty gap.
        // Reject empty rows by dash phase before walking or sorting any boundary edges.
        let sparse = matches!(self.dashes, [ink, gap] if *ink >= 0. && -*gap > hi.x - lo.x) && !solid_line;
        if many_rows && (!sparse || !work.covers(k1.abs_diff(k0).saturating_add(1))) {
            return;
        }
        // Each scanline visits every boundary edge and sorts the intersections. Charge both the
        // traversal and an n*ceil(log2(n)) upper bound for sorting, scaled to one unit per eight
        // operations, whether or not any dash is made.
        let edges: u64 = local.iter().map(|l| l.len() as u64).sum();
        let sort_levels = if edges > 1 { (u64::BITS - (edges - 1).leading_zeros()) as u64 } else { 0 };
        let crossings_charge = edges.saturating_add(edges.saturating_mul(sort_levels)) / 8 + 1;
        for k in k0..=k1 {
            if out.len() >= self.max_runs || is_set(cancel) || !work.covers(crossings_charge) {
                return;
            }
            let offset = shift_per_line * k as f64;
            if many_rows {
                work.spend(1);
                let phase = (lo.x - offset).rem_euclid(pat_len);
                if phase > self.dashes[0] && pat_len - phase > hi.x - lo.x {
                    continue;
                }
            }
            if !work.spend(crossings_charge) {
                return;
            }
            let y = k as f64 * self.spacing;
            let xs = crossings(&local, y);
            for span in xs.chunks(2) {
                let [x0, x1] = span else { continue };
                let (x0, x1) = match span_cut {
                    Some((a, b)) => (x0.max(a), x1.min(b)),
                    None => (*x0, *x1),
                };
                if span_cut.is_some() && x1 <= x0 {
                    // A view with no width (a pick with no aperture) keeps the strokes that reach
                    // its line, as dots there: a span cut to it is a point, not nothing.
                    if x1 == x0 && span_cut.is_some_and(|(a, b)| a == b) && (solid_line || self.inks(x0, offset, pat_len)) {
                        out.push(vec![self.to_world(Vec2::new(x0, y))]);
                    }
                    continue;
                }
                if solid_line {
                    out.push(vec![self.to_world(Vec2::new(x0, y)), self.to_world(Vec2::new(x1, y))]);
                } else {
                    self.dash((x0, x1), y, offset, pat_len, out, work);
                }
            }
        }
    }

    /// Whether the line draws at `x` (on a dash, or at a dot), its phase anchored at x = `offset`.
    fn inks(&self, x: f64, offset: f64, pat_len: f64) -> bool {
        let phase = (x - offset).rem_euclid(pat_len);
        let mut at = 0.0;
        let mut ink = false;
        for d in self.dashes {
            let len = d.abs();
            ink |= (*d > 0.0 && phase >= at && phase <= at + len) || (*d == 0.0 && phase == at);
            at += len;
        }
        ink
    }

    /// The dashes and dots of the span `x0..x1` of the line at `y`, phase anchored at x = `offset`.
    fn dash(&self, (x0, x1): (f64, f64), y: f64, offset: f64, pat_len: f64, out: &mut Vec<Vec<Vec2>>, work: &mut Work) {
        let start_rep = ((x0 - offset) / pat_len).floor();
        let mut x = offset + start_rep * pat_len;
        let mut guard = 0;
        'outer: while x < x1 {
            for d in self.dashes {
                guard += 1;
                if guard > 100_000 || out.len() >= self.max_runs || !work.spend(1) {
                    break 'outer;
                }
                let len = d.abs();
                if *d > 0.0 {
                    let a = x.max(x0);
                    let b = (x + len).min(x1);
                    if b > a {
                        out.push(vec![self.to_world(Vec2::new(a, y)), self.to_world(Vec2::new(b, y))]);
                    }
                } else if *d == 0.0 && x >= x0 && x <= x1 {
                    out.push(vec![self.to_world(Vec2::new(x, y))]);
                }
                x += len;
                if x >= x1 {
                    break 'outer;
                }
            }
        }
    }
}

/// The x positions where the boundary loops cross the horizontal line at `y`, in order.
fn crossings(local: &[Vec<Vec2>], y: f64) -> Vec<f64> {
    let mut xs: Vec<f64> = Vec::new();
    for l in local {
        let n = l.len();
        for i in 0..n {
            let (Some(a), Some(b)) = (l.get(i), l.get((i + 1) % n)) else { continue };
            if (a.y > y) != (b.y > y) {
                xs.push(a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y));
            }
        }
    }
    xs.sort_by(f64::total_cmp);
    xs
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::{Hatch, HatchLoop};
    use cadcraft_geom::PolyVertex;

    /// A line family with offset (dx, dy) and one with (−dx, −dy) are the same set of lines: the
    /// n-th line of one is the −n-th of the other. Patterns read from DWG and DXF files often
    /// have a negative dy (AR-CONC, AR-SAND); drawing them as if dx kept its sign scattered their
    /// dashes (the triangles of AR-CONC came apart).
    #[test]
    fn a_negative_line_offset_draws_the_same_lines() {
        let square = vec![Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)];
        let runs_for = |delta: (f64, f64)| {
            let h = Hatch {
                origin: Vec2::ZERO,
                pattern: "TEST".into(),
                solid: false,
                loops: vec![],
                scale: 1.0,
                angle: 0.0,
                associative: false,
                style: 0,
                elevation: 0.0,
                gradient: None,
                background: None,
                pattern_lines: vec![PatternLine { angle: 30.0, origin: (0.3, 0.1), delta, dashes: vec![1.0, -2.0], file: None }],
                pixel_size: None,
            };
            let mut keys: Vec<(i64, i64, i64, i64)> = pattern_lines(&Drawing::default(), &h, std::slice::from_ref(&square), 0.0, None)
                .iter()
                .filter_map(|r| {
                    let (a, b) = (r.first()?, r.last()?);
                    let (a, b) = if (a.x, a.y) <= (b.x, b.y) { (a, b) } else { (b, a) };
                    let q = |v: f64| (v * 1e6).round() as i64;
                    Some((q(a.x), q(a.y), q(b.x), q(b.y)))
                })
                .collect();
            keys.sort_unstable();
            keys
        };
        let positive = runs_for((0.7, 1.3));
        assert!(positive.len() > 50, "the pattern draws dashes: {}", positive.len());
        assert_eq!(positive, runs_for((-0.7, -1.3)));
    }

    /// A solid hatch of the round loops `(x, y, radius)`, each two half circles.
    fn discs(loops: impl IntoIterator<Item = (f64, f64, f64)>, style: u8) -> Hatch {
        let arc = |x: f64, y: f64| PolyVertex { bulge: 1.0, ..PolyVertex::new(Vec2::new(x, y)) };
        let disc = |(x, y, r): (f64, f64, f64)| HatchLoop {
            vertices: vec![arc(x - r, y), arc(x + r, y)],
            outer: true,
            boundary_flags: None,
            sources: vec![],
        };
        Hatch {
            origin: Vec2::ZERO,
            pattern: "SOLID".into(),
            solid: true,
            loops: loops.into_iter().map(disc).collect(),
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style,
            elevation: 0.0,
            gradient: None,
            background: None,
            pattern_lines: vec![],
            pixel_size: None,
        }
    }

    /// `n` separate discs of radius 3 in rows.
    fn in_rows(n: usize) -> impl Iterator<Item = (f64, f64, f64)> {
        (0..n).map(|i| ((i % 80) as f64 * 7.0, (i / 80) as f64 * 7.0, 3.0))
    }

    /// The area `h` fills, and whether all of it was filled.
    fn filled(h: &Hatch, tol: f64, coarser: &[f64]) -> (f64, bool) {
        let (tris, whole) = drawn_region(h, tol, coarser, true).1.unwrap();
        (tris.chunks(3).map(|t| ((t[1] - t[0]).cross(t[2] - t[0]) / 2.0).abs()).sum(), whole)
    }

    /// Thousands of small discs, sampled finely enough to pass the fill's edge limit, are still filled
    /// when their arcs may be flatter, at the first step (4,000) or the last (8,000).
    #[test]
    fn many_finely_drawn_discs_are_still_filled() {
        for n in [4000, 8000] {
            let h = discs(in_rows(n), 0);
            assert!(!filled(&h, 0.005, &[]).1, "{n} discs fit without it");
            let (area, whole) = filled(&h, 0.005, &[3.0, 10.0]);
            let want = n as f64 * std::f64::consts::PI * 9.0;
            assert!(whole && (area / want - 1.0).abs() < 0.03, "filled {area} of {want}");
        }
    }

    /// The Ignore style still leaves out a disc inside another when the loops are sampled finely.
    #[test]
    fn many_finely_drawn_discs_keep_their_island_style() {
        let h = discs(in_rows(8600).chain([(0.0, 0.0, 2.9)]), 2);
        assert_eq!(drawn_region(&h, 0.005, &[], false).0.len(), 8601);
        assert_eq!(drawn_region(&h, 0.005, &[3.0, 10.0], false).0.len(), 8600);
    }

    /// Thousands of islands in one outline are left out on screen as the style asks, and as AREA
    /// measures them, without flatter arcs (#5576).
    #[test]
    fn many_islands_in_an_outline_keep_their_island_style() {
        let (islands, outline) = (2500, (277.0, 110.0, 400.0));
        // The last disc is an island of the first island.
        let loops = || in_rows(islands).chain([outline, (0.0, 0.0, 1.0)]);
        let whole = std::f64::consts::PI * 400.0 * 400.0;
        for (style, holes) in [(1, islands), (2, 0)] {
            let h = discs(loops(), style);
            let (kept, styled) = styled_loops(&h, 0.05);
            assert!(styled && kept.len() == holes + 1, "style {style} kept {} loops", kept.len());
            let want = whole - holes as f64 * std::f64::consts::PI * 9.0;
            let (area, _) = filled(&h, 0.05, &[]);
            assert!((area / want - 1.0).abs() < 0.01, "style {style} filled {area} of {want}");
        }
    }

    /// A caller that doesn't ask for flatter arcs (the screen, SVG, PNG) gets the shape it asked for,
    /// also where separate discs are too many to test for islands.
    #[test]
    fn separate_discs_too_many_to_test_for_islands_keep_their_shape() {
        let [plain, ignore] = [0, 2].map(|style| discs(in_rows(15_000), style));
        assert!(!styled_loops(&ignore, 0.5).1, "few enough to test");
        assert_eq!(drawn_region(&ignore, 0.5, crate::Options::default().coarser_hatches, true), drawn_region(&plain, 0.5, &[], true));
    }

    /// Lines across thousands of discs sampled finely, more work than one hatch may take, are all
    /// drawn when the arcs may be flatter.
    #[test]
    fn lines_across_many_finely_drawn_discs_are_all_drawn() {
        let h = Hatch { pattern: "ANSI31".into(), solid: false, ..discs(in_rows(4000), 0) };
        let d = Drawing::new_metric();
        let count = |tol: f64, coarser: &[f64]| {
            let (loops, _, left) = drawn_region(&h, tol, coarser, false);
            drawn_lines(&h, &loops, tol, left, |loops| pattern_lines_until(&d, &h, loops, 0.0, None, true, None)).0.len()
        };
        // A line that only grazes a disc may miss its flatter copy.
        let most = count(0.05, &[]) * 99 / 100;
        assert!(count(0.005, &[]) < most, "the lines fit without it");
        assert!(count(0.005, &[3.0, 10.0]) >= most);
    }

    /// Lines that didn't all fit are kept when flatter arcs give fewer still, or lose a family, but
    /// not when flatter arcs give all the lines there are.
    #[test]
    fn a_flatter_try_never_leaves_fewer_lines() {
        let h = discs(in_rows(2), 0);
        let line = vec![Vec2::ZERO, Vec2::new(1.0, 0.0)];
        let fine = fill_loops(&h, 0.005);
        let runs = |n: usize, ran_out: bool, families: [bool; 2]| PatternRuns { runs: vec![line.clone(); n], ran_out, families: families.to_vec() };
        let drawn = |n: usize, ran_out: bool, families: [bool; 2]| {
            let lines = |loops: &[Vec<Vec2>]| if loops == fine { runs(3, true, [true, false]) } else { runs(n, ran_out, families) };
            let (out, resampled) = drawn_lines(&h, &fine, 0.005, &[3.0, 10.0], lines);
            (out.len(), resampled.is_some())
        };
        for (n, ran_out, families) in [(0, false, [false, false]), (2, true, [true, true]), (4, true, [false, true]), (2, false, [false, true])] {
            assert_eq!(drawn(n, ran_out, families), (3, false), "took {n} runs of families {families:?}, ran out: {ran_out}");
        }
        assert_eq!(drawn(2, false, [true, true]), (2, true), "all the lines there are");
    }

    /// A background is filled over the same boundary as pattern lines that needed flatter arcs, though
    /// it would have fitted without them.
    #[test]
    fn a_background_shares_the_boundary_of_flatter_pattern_lines() {
        let h = Hatch { pattern: "ANSI31".into(), solid: false, background: Some(Color::Index(1)), ..discs(in_rows(3000), 0) };
        assert!(filled(&h, 0.005, &[]).1, "the background fits without it");
        let mut d = Drawing::new_metric();
        d.add(&cadcraft_doc::Space::Model, Default::default(), cadcraft_doc::EntityKind::Hatch(h.clone())).unwrap();
        let opts = crate::Options { tolerance: 0.005, coarser_hatches: &[3.0, 10.0], ..Default::default() };
        let list = crate::build(&d, &cadcraft_doc::Space::Model, &opts);
        let area: f64 = list.tris.chunks(3).map(|t| ((t[1] - t[0]).cross(t[2] - t[0]) / 2.0).abs()).sum();
        // Flatter chords cut more off each disc.
        assert!(area > 0.0 && area < filled(&h, 0.005, &[]).0 * 0.999, "background of {area}");
    }

    /// A disc a file holds twice is dropped, not cancelled out, also after more discs than the budget
    /// for comparing them covers.
    #[test]
    fn a_repeated_disc_is_dropped_after_many_others() {
        let h = discs(in_rows(200).chain(in_rows(200).last()), 0);
        assert_eq!(fill_loops(&h, 0.005).len(), 200);
    }

    #[test]
    fn fill_loops_deduplicates_coincident_loops() {
        let loop1 = HatchLoop {
            vertices: vec![
                PolyVertex::new(Vec2::new(0.0, 0.0)),
                PolyVertex::new(Vec2::new(10.0, 0.0)),
                PolyVertex::new(Vec2::new(10.0, 10.0)),
                PolyVertex::new(Vec2::new(0.0, 10.0)),
            ],
            outer: true,
            boundary_flags: None,
            sources: vec![],
        };
        let loop2 = loop1.clone();
        let hatch = Hatch {
            origin: Vec2::ZERO,
            pattern: "SOLID".into(),
            solid: true,
            loops: vec![loop1, loop2],
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            background: None,
            pattern_lines: vec![],
            pixel_size: None,
        };
        let loops = fill_loops(&hatch, 1e-4);
        assert_eq!(loops.len(), 1, "fill_loops must deduplicate duplicate loops");
        let tris = crate::fill::triangulate_evenodd(&loops);
        let area: f64 = tris.chunks(3).map(|t| ((t[1] - t[0]).cross(t[2] - t[0]) / 2.0).abs()).sum();
        assert!((area - 100.0).abs() < 1e-6, "triangulated area must be 100.0, not zero");
    }
}

#[cfg(test)]
mod role_dedup_tests {
    use super::*;
    use cadcraft_doc::{Hatch, HatchLoop};
    use cadcraft_geom::PolyVertex;

    fn square(x0: f64, x1: f64, outer: bool) -> HatchLoop {
        HatchLoop {
            vertices: [(x0, x0), (x1, x0), (x1, x1), (x0, x1)].iter().map(|&(x, y)| PolyVertex::new(Vec2::new(x, y))).collect(),
            outer,
            boundary_flags: None,
            sources: vec![],
        }
    }

    /// The same boundary as outer and island loops: repeats within a role collapse first, then an
    /// outer loop and an island cancel, so the fill doesn't depend on the loops' order.
    #[test]
    fn coincident_loops_give_the_same_fill_in_any_order() {
        let hatch = |loops: Vec<HatchLoop>| Hatch {
            origin: Vec2::ZERO,
            pattern: "SOLID".into(),
            solid: true,
            loops,
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            background: None,
            pattern_lines: vec![],
            pixel_size: None,
        };
        let inner = |o: bool| square(40.0, 60.0, o);
        for order in [vec![true, false, true], vec![true, true, false], vec![false, true, true]] {
            let mut loops = vec![square(0.0, 100.0, true)];
            loops.extend(order.iter().map(|&o| inner(o)));
            let kept = fill_loops(&hatch(loops), 1e-4);
            assert_eq!(kept.len(), 1, "{order:?}: only the enclosing square is left");
        }
    }

    /// Loops that share an edge nest by what they enclose, whichever vertex each one starts at.
    #[test]
    fn loops_sharing_an_edge_nest_by_what_they_enclose() {
        let pts = |v: &[(f64, f64)]| v.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>();
        let outer = pts(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        let cases = [
            ("island on the top edge", outer.clone(), pts(&[(2.0, 10.0), (8.0, 10.0), (8.0, 8.0), (2.0, 8.0)]), [0, 1]),
            ("beside the bottom edge", outer.clone(), pts(&[(2.0, 0.0), (8.0, 0.0), (8.0, -3.0), (2.0, -3.0)]), [0, 0]),
            (
                "side by side on a slanted edge",
                pts(&[(0.0, 0.0), (10.0, 1.0), (10.0, 11.0), (0.0, 10.0)]),
                pts(&[(0.0, 0.0), (10.0, 1.0), (10.0, -2.0), (0.0, -3.0)]),
                [0, 0],
            ),
            ("the same square with one more vertex", outer, pts(&[(0.0, 0.0), (5.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]), [0, 1]),
        ];
        for (name, a, b, want) in cases {
            for i in 0..a.len() {
                for j in 0..b.len() {
                    let (mut a, mut b) = (a.clone(), b.clone());
                    a.rotate_left(i);
                    b.rotate_left(j);
                    assert_eq!(nesting_depths(&[&a, &b]), want, "{name}, started at {i} and {j}");
                    a.reverse();
                    assert_eq!(nesting_depths(&[&a, &b]), want, "{name}, started at {i} and {j}, one reversed");
                }
            }
        }
        // The lobes of a loop that crosses itself cancel out in its net area; it still encloses an island in one of them.
        let bowtie = pts(&[(0.0, 0.0), (10.0, 10.0), (10.0, 0.0), (0.0, 10.0)]);
        let island = pts(&[(7.0, 4.0), (9.0, 4.0), (9.0, 6.0), (7.0, 6.0)]);
        assert_eq!(nesting_depths(&[&bowtie, &island]), [0, 1], "an island in a lobe of a bowtie");
        assert_eq!(nesting_depths(&[&island, &bowtie]), [1, 0], "the same, the island first");
        let square = pts(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        assert_eq!(nesting_depths(&[&bowtie, &square]), [1, 0], "a bowtie as wide and high as the square around it");
        let diamond = pts(&[(5.0, 0.0), (10.0, 5.0), (5.0, 10.0), (0.0, 5.0)]);
        assert_eq!(nesting_depths(&[&diamond, &square]), [1, 0], "a diamond through the middles of a square's sides");
        // A spike out past the outer loop and back makes the island's box the larger one, but fills nothing.
        let long_spike = pts(&[(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (8.0, 100.0), (8.0, 8.0), (2.0, 8.0)]);
        assert_eq!(nesting_depths(&[&square, &long_spike]), [0, 1], "an island with a spike past the outer loop");
        // The lobes of an hourglass meet halfway up, where it has no width.
        let hourglass = pts(&[(0.0, 0.0), (10.0, 10.0), (0.0, 10.0), (10.0, 0.0)]);
        let frame = pts(&[(-1.0, -1.0), (11.0, -1.0), (11.0, 11.0), (-1.0, 11.0)]);
        assert_eq!(nesting_depths(&[&hourglass, &frame]), [1, 0], "an hourglass in a square");
        // Far from the origin, loops one representable step high or wide have no world coordinate between their edges.
        let far = 2f64.powi(50);
        let wide = pts(&[(0.0, far - 1.0), (10.0, far - 1.0), (10.0, far + 2.0), (0.0, far + 2.0)]);
        let thin = pts(&[(2.0, far + 0.25), (8.0, far + 0.25), (8.0, far + 0.5), (2.0, far + 0.5)]);
        assert_eq!(nesting_depths(&[&wide, &thin]), [0, 1], "an island one step high");
        let beside = pts(&[(-8.0, far + 0.5), (-2.0, far + 0.5), (0.0, far + 0.25)]);
        assert_eq!(nesting_depths(&[&wide, &beside]), [0, 0], "a triangle touching the left edge from outside");
        let tall = pts(&[(far - 10.0, -1.0), (far, -1.0), (far, 2.0), (far - 10.0, 2.0)]);
        let sliver = pts(&[(far - 0.125, 0.0), (far, 0.0), (far, 1.0), (far - 0.125, 1.0)]);
        assert_eq!(nesting_depths(&[&tall, &sliver]), [0, 1], "an island one step wide on the right edge");
        // A spike drawn up the outer loop's edge and back is the tallest part of the island, with nothing inside it.
        let outer = pts(&[(0.0, 0.0), (10.0, 0.0), (10.0, 20.0), (0.0, 20.0)]);
        let spiked = pts(&[(2.0, 2.0), (10.0, 2.0), (10.0, 8.0), (10.0, 20.0), (10.0, 8.0), (2.0, 8.0)]);
        assert_eq!(nesting_depths(&[&outer, &spiked]), [0, 1], "an island with a spike along the shared edge");
        // Part of this island is one representable step wide, far from the island's first vertex.
        let outer = pts(&[(-1.0, -1.0), (far + 0.5, -1.0), (far + 0.5, 5.0), (-1.0, 5.0)]);
        let hooked = pts(&[
            (0.0, 0.0),
            (0.125, 0.0),
            (0.125, 1.0),
            (far + 0.5, 1.0),
            (far + 0.5, 2.0),
            (far + 0.25, 2.0),
            (far + 0.25, 1.0625),
            (0.125, 1.0625),
            (0.125, 4.0),
            (0.0, 4.0),
        ]);
        assert_eq!(nesting_depths(&[&outer, &hooked]), [0, 1], "an island whose far part has no width to take a point in");
        assert_eq!(nesting_depths(&[&[], &pts(&[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0)])]), [0, 0], "loops with no inside");
    }
}

#[cfg(test)]
mod role_dedup_scale_tests {
    use super::*;

    /// Many distinct loops (as an adversarial file may hold) are sorted out quickly: only loops
    /// that could match are looked at, and once the budget is spent none are.
    #[test]
    fn many_distinct_loops_are_handled_quickly() {
        let tri = |k: usize| {
            let x = k as f64;
            vec![Vec2::new(x, 0.0), Vec2::new(x + 0.5, 0.0), Vec2::new(x, 0.5)]
        };
        let loops: Vec<(usize, bool, Vec<Vec2>)> = (0..40_000).map(|k| (k, k % 2 == 0, tri(k))).collect();
        let start = std::time::Instant::now();
        let kept = dedup_roles(loops);
        assert_eq!(kept.len(), 40_000);
        assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
    }
}

#[cfg(test)]
mod dedup_budget_tests {
    use super::*;
    /// Loops with different vertex counts leave enough comparison fuel to remove a later duplicate.
    #[test]
    fn unequal_loops_do_not_spend_the_comparison_budget() {
        // The old estimate exhausted the budget on this unequal pair before seeing the triangle.
        let a = vec![Vec2::ZERO; 5_000];
        let b = vec![Vec2::ZERO; 5_001];
        let tri = vec![Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)];
        let mut loops = vec![a, b, tri.clone(), tri];
        dedup_polygons(&mut loops);
        assert_eq!(loops.len(), 3);
    }

    fn test_hatch(loops: Vec<cadcraft_doc::HatchLoop>) -> Hatch {
        Hatch {
            pattern: "SOLID".into(),
            solid: true,
            loops,
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 1,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: Vec::new(),
            pixel_size: None,
        }
    }

    #[test]
    fn preserving_arcs_dedups_unit_circle_across_arc_segmentations() {
        let two_halves = vec![PolyVertex::with_bulge(Vec2::new(1.0, 0.0), 1.0), PolyVertex::with_bulge(Vec2::new(-1.0, 0.0), 1.0)];
        let step = std::f64::consts::TAU / 36.0;
        let bulge = (step / 4.0).tan();
        let thirty_six: Vec<PolyVertex> = (0..36)
            .map(|i| {
                let a = step * i as f64;
                PolyVertex::with_bulge(Vec2::new(a.cos(), a.sin()), bulge)
            })
            .collect();
        let h = test_hatch(vec![
            cadcraft_doc::HatchLoop { vertices: two_halves, outer: true, boundary_flags: None, sources: Vec::new() },
            cadcraft_doc::HatchLoop { vertices: thirty_six, outer: true, boundary_flags: None, sources: Vec::new() },
        ]);
        assert_eq!(styled_loops(&h, 1e-3).0.len(), 1, "drawing deduplicates the two circles");
        assert_eq!(styled_loops_preserving_arcs(&h, 1e-3).unwrap().0.len(), 1, "preserving_arcs must also deduplicate the two circles");
    }

    #[test]
    fn exact_budget_fit_without_refusal_is_not_reported_spent() {
        // 2,000,000 straight segments consume 2 points each = exactly MAX_TESSELLATED_POINTS (4,000,000),
        // without refusing a single segment.
        let n = cadcraft_geom::MAX_TESSELLATED_POINTS / 2;
        let mut vertices = Vec::with_capacity(n);
        for i in 0..n - 1 {
            vertices.push(PolyVertex::new(Vec2::new(i as f64, 0.0)));
        }
        vertices.push(PolyVertex::new(Vec2::new(0.0, 1.0)));
        let h = test_hatch(vec![cadcraft_doc::HatchLoop { vertices, outer: true, boundary_flags: None, sources: Vec::new() }]);
        let (loops, styled, spent) = styled_loops_with_budget(&h, 1e-3, false);
        assert!(!spent, "exact fit without refusing a segment must not report spent");
        assert!(styled);
        assert_eq!(loops.len(), 1);
    }
}
