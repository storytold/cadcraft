//! The outline of a filled primitive, for the selection and hover highlight: the boundary of the
//! region its triangles cover, chained into polylines so a dash pattern runs along it.
//!
//! An edge two triangles share is inside the region; an edge only one triangle has is on its
//! boundary. Triangulations from lyon share edges exactly. The slab filler
//! ([`crate::fill::triangulate_evenodd`]) cuts at horizontal lines where the trapezoids above and
//! below need not end at the same x, so horizontal edges are split at every x on their line and
//! a piece is boundary when an odd number of edges cover it.

use cadcraft_geom::{Bounds2, Vec2};

/// Triangle vertices beyond which a highlight is the bounding box (a hatch or wide polyline
/// covering the screen does not need its exact boundary to show it is selected).
const MAX_VERTS: usize = 600_000;

/// Triangle vertices beyond which [`fill_boundary`] gives the bounding box too: a selection works
/// the boundary of a very large fill out again on every mouse move, TRIM's Fence preview twice, and
/// at this size that already takes about half a second each time. A hatch with a simple boundary
/// ends near 1.2 million, at the most edges a fill takes; one whose boundary crosses itself very
/// often can have more than 2 million, and so can a wide polyline from about 170,000 vertices.
const MAX_BOUNDARY_VERTS: usize = 2_000_000;

/// Edges collected before those that cancel out are first let go.
const EDGES_BEFORE_CANCEL: usize = 500_000;

/// The outline of the region `tris` covers for a highlight: its [`fill_boundary`], or for a large
/// input its bounding box.
pub fn fill_outlines(tris: &[Vec2]) -> Vec<Vec<Vec2>> {
    boundary_within(tris, MAX_VERTS)
}

/// Closed polylines (first point repeated last) around the region `tris` covers, three vertices
/// per triangle. Empty for no triangles; past `MAX_BOUNDARY_VERTS` (2 million) vertices still the
/// bounding box. What a pick or a selection tests: a bounding box in its place is hit where
/// nothing is drawn (#3910).
pub fn fill_boundary(tris: &[Vec2]) -> Vec<Vec<Vec2>> {
    boundary_within(tris, MAX_BOUNDARY_VERTS)
}

/// [`fill_boundary`] of up to `max` vertices, the bounding box of more.
fn boundary_within(tris: &[Vec2], max: usize) -> Vec<Vec<Vec2>> {
    if tris.len() > max {
        let b = Bounds2::from_points(tris.iter().copied().filter(|p| p.is_finite()));
        if b.is_empty() {
            return Vec::new();
        }
        return vec![vec![b.min, Vec2::new(b.max.x, b.min.y), b.max, Vec2::new(b.min.x, b.max.y), b.min]];
    }
    let mut edges: Vec<(Key, Key)> = Vec::new();
    let mut flat: Vec<Flat> = Vec::new();
    let mut room = EDGES_BEFORE_CANCEL;
    for [p, q, r] in tris.as_chunks::<3>().0 {
        // The edges of the triangle before are the last ones: two halves of a trapezoid share one.
        let before = edges.len().saturating_sub(3);
        for (a, b) in [(*p, *q), (*q, *r), (*r, *p)] {
            let (a, b) = (norm(a), norm(b));
            if !(a.is_finite() && b.is_finite()) || key(a) == key(b) {
                continue;
            }
            if a.y.to_bits() == b.y.to_bits() {
                // The strip before this one often ends in the very edge this one starts from.
                let edge = (a.y.to_bits(), a.x.min(b.x), a.x.max(b.x));
                let recent = flat.len().saturating_sub(4);
                match flat.iter().skip(recent).position(|e| *e == edge) {
                    Some(i) => {
                        flat.swap_remove(recent + i);
                    }
                    None => flat.push(edge),
                }
            } else {
                let (ka, kb) = (key(a), key(b));
                let edge = if ka < kb { (ka, kb) } else { (kb, ka) };
                match edges.iter().skip(before).position(|e| *e == edge) {
                    Some(i) => {
                        edges.swap_remove(before + i);
                    }
                    None => edges.push(edge),
                }
            }
        }
        if edges.len() + flat.len() > room {
            (edges, flat) = (odd_edges(edges), odd_flats(flat));
            // At least as many again before the next pass, so the passes stay few.
            room = EDGES_BEFORE_CANCEL + 2 * (edges.len() + flat.len());
        }
    }
    let mut segs: Vec<(Vec2, Vec2)> = odd_edges(edges).into_iter().map(|(a, b)| (unkey(a), unkey(b))).collect();
    segs.extend(odd_flats(flat).into_iter().map(|(y, x0, x1)| (Vec2::new(x0, f64::from_bits(y)), Vec2::new(x1, f64::from_bits(y)))));
    chain(segs)
}

/// Closed polylines around the union of the region `tris` covers, where the triangles may overlap
/// (a wide polyline's segment bands and corner wedges, or a band that crosses itself): the
/// triangles are filled again by the non-zero rule ([`crate::fill::triangulate_nonzero_whole`]),
/// so where pieces overlap no edge of one is left inside another. [`fill_boundary`] of `tris`
/// itself when that fill would be left part-done (very large or hostile inputs). It is what is
/// drawn of a wide polyline with fill off, not a highlight, so no box stands in for a large one.
pub fn union_outlines(tris: &[Vec2]) -> Vec<Vec<Vec2>> {
    // Every triangle as a counter-clockwise loop: the non-zero rule fills what any of them covers.
    let loops: Vec<Vec<Vec2>> = tris
        .as_chunks::<3>()
        .0
        .iter()
        .filter_map(|&[a, b, c]| {
            let turn = (b - a).cross(c - a);
            (turn.is_finite() && turn != 0.0).then(|| if turn > 0.0 { vec![a, b, c] } else { vec![a, c, b] })
        })
        .collect();
    match crate::fill::triangulate_nonzero_whole(&loops) {
        (union, true) => fill_boundary(&union),
        _ => fill_boundary(tris),
    }
}

type Key = (u64, u64);

/// A horizontal edge: its y (as bits) and its ends' x, the smaller first.
type Flat = (u64, f64, f64);

/// Each of `edges` that is there an odd number of times, once.
fn odd_edges(mut edges: Vec<(Key, Key)>) -> Vec<(Key, Key)> {
    edges.sort_unstable();
    edges.chunk_by(|a, b| a == b).filter(|same| same.len() % 2 == 1).filter_map(|same| same.first().copied()).collect()
}

/// The parts of horizontal lines that an odd number of `flats` cover ([`odd_cover`] of each line).
/// Taking them in place of `flats` changes nothing for edges met later.
fn odd_flats(mut flats: Vec<Flat>) -> Vec<Flat> {
    flats.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)).then_with(|| a.2.total_cmp(&b.2)));
    let mut out = Vec::new();
    for line in flats.chunk_by(|a, b| a.0 == b.0) {
        match line {
            [one] => out.push(*one),
            [a, b] if a == b => {}
            _ => {
                let spans: Vec<(f64, f64)> = line.iter().map(|&(_, x0, x1)| (x0, x1)).collect();
                out.extend(line.first().into_iter().flat_map(|l| odd_cover(&spans).into_iter().map(|(x0, x1)| (l.0, x0, x1))));
            }
        }
    }
    out
}

/// -0.0 and 0.0 must meet.
fn norm(p: Vec2) -> Vec2 {
    Vec2::new(p.x + 0.0, p.y + 0.0)
}

fn key(p: Vec2) -> Key {
    (p.x.to_bits(), p.y.to_bits())
}

fn unkey(k: Key) -> Vec2 {
    Vec2::new(f64::from_bits(k.0), f64::from_bits(k.1))
}

/// The parts of a line covered by an odd number of `spans`, merged into maximal runs.
fn odd_cover(spans: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut xs: Vec<f64> = spans.iter().flat_map(|&(a, b)| [a, b]).collect();
    xs.sort_by(f64::total_cmp);
    xs.dedup_by(|a, b| a.to_bits() == b.to_bits());
    // Coverage changes only at span ends: +1 where a span starts, -1 where one ends.
    let mut delta = vec![0i64; xs.len()];
    for &(a, b) in spans {
        let (Ok(i), Ok(j)) = (xs.binary_search_by(|x| x.total_cmp(&a)), xs.binary_search_by(|x| x.total_cmp(&b))) else { continue };
        if let Some(d) = delta.get_mut(i) {
            *d += 1;
        }
        if let Some(d) = delta.get_mut(j) {
            *d -= 1;
        }
    }
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut cover = 0i64;
    for (w, d) in xs.windows(2).zip(&delta) {
        cover += d;
        let [x0, x1] = *w else { continue };
        if cover % 2 != 0 {
            match out.last_mut() {
                Some(last) if last.1.to_bits() == x0.to_bits() => last.1 = x1,
                _ => out.push((x0, x1)),
            }
        }
    }
    out
}

/// Joins segments that share end points into polylines (closed loops come back to their start).
fn chain(mut segs: Vec<(Vec2, Vec2)>) -> Vec<Vec<Vec2>> {
    // Hash-map iteration must not choose a contour's starting point or direction: each
    // redraw would shift the dash phase. Canonicalize endpoints and traversal order using
    // coordinates, so translating a region keeps the same starts and directions too.
    let cmp = |a: Vec2, b: Vec2| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y));
    for (a, b) in &mut segs {
        if cmp(*a, *b).is_gt() {
            std::mem::swap(a, b);
        }
    }
    segs.sort_unstable_by(|(a, b), (c, d)| cmp(*a, *c).then_with(|| cmp(*b, *d)));
    // The ends of the segments (end `2 * i` and `2 * i + 1` are segment `i`'s), those at one vertex
    // side by side: a vertex is the run of `ends` that `runs` gives, with a cursor past the used
    // ones, so many segments meeting at one vertex are each examined once rather than from the
    // start on every visit.
    let mut ends: Vec<(Vec2, usize)> = segs.iter().map(|s| s.0).zip((0..).step_by(2)).collect();
    ends.extend(segs.iter().map(|s| s.1).zip((1..).step_by(2)));
    ends.sort_by(|(a, i), (b, j)| cmp(*a, *b).then(i.cmp(j)));
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut vertex_of = vec![0; ends.len()];
    let mut from = 0;
    for run in ends.chunk_by(|a, b| key(a.0) == key(b.0)) {
        for (_, end) in run {
            if let Some(v) = vertex_of.get_mut(*end) {
                *v = runs.len();
            }
        }
        runs.push((from, from + run.len()));
        from += run.len();
    }
    let mut used = vec![false; segs.len()];
    let mut out = Vec::new();
    for start in 0..segs.len() {
        if used.get(start).copied().unwrap_or(true) {
            continue;
        }
        let Some(&(a, b)) = segs.get(start) else { continue };
        if let Some(u) = used.get_mut(start) {
            *u = true;
        }
        let mut line = vec![a, b];
        let mut end = 2 * start + 1;
        // Each step uses one segment, so the walk ends within `segs.len()` steps.
        loop {
            let next = vertex_of.get(end).and_then(|v| runs.get_mut(*v)).and_then(|(cursor, to)| {
                while *cursor < *to {
                    if let Some(&(_, e)) = ends.get(*cursor)
                        && !used.get(e / 2).copied().unwrap_or(true)
                    {
                        return Some(e);
                    }
                    *cursor += 1;
                }
                None
            });
            let Some(met) = next else { break };
            if let Some(u) = used.get_mut(met / 2) {
                *u = true;
            }
            // On to the other end of the segment met here.
            end = met ^ 1;
            let Some(&(p, q)) = segs.get(met / 2) else { break };
            line.push(if end % 2 == 0 { p } else { q });
        }
        out.push(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total_len(lines: &[Vec<Vec2>]) -> f64 {
        lines.iter().flat_map(|l| l.windows(2).map(|w| w[0].dist(w[1]))).sum()
    }

    /// Thousands of lobes meeting at one vertex chain in one pass over that vertex's segments.
    #[test]
    fn many_lobes_at_one_vertex_chain_quickly() {
        let mut tris = Vec::new();
        for i in 0..20_000 {
            let x = f64::from(i + 1);
            tris.extend_from_slice(&[Vec2::ZERO, Vec2::new(x, 1.0), Vec2::new(x + 0.5, 2.0)]);
        }
        // No wall-clock bound (flaky on loaded runners): a quadratic scan would make this test crawl
        // rather than fail, so check the output is complete instead.
        let lines = fill_outlines(&tris);
        assert_eq!(lines.iter().map(|l| l.len() - 1).sum::<usize>(), 60_000, "every triangle edge is emitted once");
    }

    #[test]
    fn a_square_of_two_triangles_is_one_loop() {
        let (a, b, c, d) = (Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(2.0, 1.0), Vec2::new(0.0, 1.0));
        let lines = fill_outlines(&[a, b, c, a, c, d]);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines.first().map(Vec::len), Some(5), "closed: four corners and back");
        assert!((total_len(&lines) - 6.0).abs() < 1e-12, "the diagonal is inside");
    }

    #[test]
    fn a_ring_from_the_slab_filler_has_two_clean_loops() {
        let ring = |r: f64| (0..32).map(|i| Vec2::polar(Vec2::ZERO, r, f64::from(i) / 32.0 * std::f64::consts::TAU)).collect::<Vec<_>>();
        let tris = crate::fill::triangulate_evenodd(&[ring(10.0), ring(6.0)]);
        let lines = fill_outlines(&tris);
        let perimeter = |r: f64| 32.0 * 2.0 * r * (std::f64::consts::PI / 32.0).sin();
        let expected = perimeter(10.0) + perimeter(6.0);
        assert!((total_len(&lines) - expected).abs() < 1e-6, "{} vs {expected}: no slab cuts left inside", total_len(&lines));
        assert!(lines.iter().all(|l| l.first().zip(l.last()).is_some_and(|(a, b)| a.dist(*b) < 1e-9)), "loops close");
    }

    #[test]
    fn contours_keep_their_start_direction_and_order_between_calls() {
        let p = |x, y| Vec2::new(x, y);
        // An outline-font-like hole and a separate filled island, triangulated by slabs.
        let tris = crate::fill::triangulate_evenodd(&[
            vec![p(-4.0, -3.0), p(5.0, -3.0), p(5.0, 6.0), p(-4.0, 6.0)],
            vec![p(-2.0, -1.0), p(3.0, -1.0), p(3.0, 4.0), p(-2.0, 4.0)],
            vec![p(8.0, 0.0), p(11.0, 0.0), p(11.0, 2.0), p(8.0, 2.0)],
        ]);
        let expected = fill_outlines(&tris);
        assert_eq!(expected.len(), 3);
        for _ in 0..64 {
            assert_eq!(fill_outlines(&tris), expected, "a repaint must not move the dash origin or reverse its direction");
        }
        let reversed: Vec<Vec2> = tris.as_chunks::<3>().0.iter().rev().flat_map(|tri| tri.iter().rev().copied()).collect();
        assert_eq!(fill_outlines(&reversed), expected, "triangle order and winding do not move the contour's dash origin");
        let shift = p(100.0, 100.0);
        let moved: Vec<_> = tris.iter().map(|q| *q + shift).collect();
        let moved_expected: Vec<Vec<_>> = expected.iter().map(|line| line.iter().map(|q| *q + shift).collect()).collect();
        assert_eq!(fill_outlines(&moved), moved_expected, "translation preserves the contour's relative dash anchor");
    }

    /// Loops of a fill that touch along part of an edge, upright or slanted, in either order, are
    /// one region: its outline runs round both, not along the part they share.
    #[test]
    fn loops_touching_along_an_edge_have_one_outline() {
        let p = |x, y| Vec2::new(x, y);
        let (a, b) = (vec![p(0.0, 0.0), p(1.0, 0.0), p(1.0, 1.0), p(0.0, 1.0)], vec![p(1.0, 0.0), p(2.0, 0.0), p(2.0, 2.0), p(1.0, 2.0)]);
        for loops in [[a.clone(), b.clone()], [b, a]] {
            let lines = fill_outlines(&crate::fill::triangulate_evenodd(&loops));
            assert!(lines.len() == 1 && (total_len(&lines) - 8.0).abs() < 1e-12, "{lines:?}");
        }
        // Touching over the middle of both: each is carried on below or above that stretch.
        let (a, b) = (vec![p(0.0, 0.0), p(1.0, 0.0), p(1.0, 2.0), p(0.0, 2.0)], vec![p(1.0, 1.0), p(2.0, 1.0), p(2.0, 3.0), p(1.0, 3.0)]);
        let lines = fill_outlines(&crate::fill::triangulate_evenodd(&[a, b]));
        assert!(lines.len() == 1 && (total_len(&lines) - 10.0).abs() < 1e-12, "{lines:?}");
        let slanted = crate::fill::triangulate_evenodd(&[vec![p(0.0, 0.0), p(2.0, 2.0), p(0.0, 2.0)], vec![p(0.0, 0.0), p(4.0, 0.0), p(4.0, 4.0)]]);
        let lines = fill_outlines(&slanted);
        assert!(lines.len() == 1 && (total_len(&lines) - (12.0 + 8f64.sqrt())).abs() < 1e-12, "{lines:?}");
    }

    /// Edges are let go part way through, and the boundary has no seam where that happens; no
    /// bounding box stands in for it. A highlight of so many triangles is the box.
    #[test]
    fn a_very_large_fill_has_its_real_boundary() {
        let p = Vec2::new;
        // An L 40 x 40, empty at the top right, of strips each cut at its own places.
        let strips = 80_000;
        let mut tris = Vec::new();
        let y = |i: u32| 40.0 * f64::from(i) / f64::from(strips);
        for i in 0..strips {
            let (y0, y1, x) = (y(i), y(i + 1), if i < strips / 2 { 40.0 } else { 20.0 });
            let cut = 1.0 + 18.0 * f64::from(i % 97) / 97.0;
            for (a, b) in [(0.0, cut), (cut, x)] {
                tris.extend([p(a, y0), p(b, y0), p(b, y1), p(a, y0), p(b, y1), p(a, y1)]);
            }
        }
        assert!(tris.len() > MAX_VERTS && strips as usize * 8 > EDGES_BEFORE_CANCEL);
        let lines = fill_boundary(&tris);
        assert!(lines.len() == 1 && (total_len(&lines) - 160.0).abs() < 1e-6, "{} lines, {} long", lines.len(), total_len(&lines));
        let corner = p(20.0, 20.0);
        assert!(lines.iter().flatten().any(|q| *q == corner), "it turns in at the empty corner");
        assert!(union_outlines(&tris).iter().flatten().any(|q| *q == corner), "so does what is drawn of it with fill off");
        assert!(fill_outlines(&tris).iter().flatten().all(|q| *q != corner), "the highlight's box does not");
    }

    #[test]
    fn huge_and_hostile_inputs_do_not_panic() {
        assert!(fill_outlines(&[]).is_empty());
        let nan = Vec2::new(f64::NAN, 1.0);
        let _ = fill_outlines(&[nan, Vec2::ZERO, Vec2::new(1.0, 1.0), Vec2::ZERO, Vec2::ZERO]);
        let _ = fill_outlines(&[Vec2::new(f64::INFINITY, 0.0), Vec2::new(-0.0, 0.0), Vec2::new(0.0, -0.0)]);
        let big = vec![Vec2::new(1.0, 2.0); MAX_VERTS + 3];
        assert_eq!(fill_outlines(&big).len(), 1, "falls back to the bounding box");
        assert!(fill_boundary(&big).is_empty(), "all in one point: no boundary");
    }
}
