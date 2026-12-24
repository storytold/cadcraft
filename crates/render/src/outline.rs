//! The outline of a filled primitive, for the selection and hover highlight: the boundary of the
//! region its triangles cover, chained into polylines so a dash pattern runs along it.
//!
//! An edge two triangles share is inside the region; an edge only one triangle has is on its
//! boundary. Triangulations from lyon share edges exactly. The slab filler
//! ([`crate::fill::triangulate_evenodd`]) cuts at horizontal lines where the trapezoids above and
//! below need not end at the same x, so horizontal edges are split at every x on their line and
//! a piece is boundary when an odd number of edges cover it.

use std::collections::HashMap;

use cadcraft_geom::{Bounds2, Vec2};

/// Triangle vertices beyond which the outline is the bounding box (a hatch or wide polyline
/// covering the screen does not need its exact boundary to show it is selected).
const MAX_VERTS: usize = 600_000;

/// Closed polylines (first point repeated last) around the region `tris` covers, three vertices
/// per triangle. Empty for no triangles; the bounding box for very large inputs.
pub fn fill_outlines(tris: &[Vec2]) -> Vec<Vec<Vec2>> {
    if tris.len() > MAX_VERTS {
        let b = Bounds2::from_points(tris.iter().copied().filter(|p| p.is_finite()));
        if b.is_empty() {
            return Vec::new();
        }
        return vec![vec![b.min, Vec2::new(b.max.x, b.min.y), b.max, Vec2::new(b.min.x, b.max.y), b.min]];
    }
    let mut edges: HashMap<(Key, Key), u32> = HashMap::new();
    let mut flat: HashMap<u64, Vec<(f64, f64)>> = HashMap::new();
    for [p, q, r] in tris.as_chunks::<3>().0 {
        for (a, b) in [(*p, *q), (*q, *r), (*r, *p)] {
            let (a, b) = (norm(a), norm(b));
            if !(a.is_finite() && b.is_finite()) || key(a) == key(b) {
                continue;
            }
            if a.y.to_bits() == b.y.to_bits() {
                flat.entry(a.y.to_bits()).or_default().push((a.x.min(b.x), a.x.max(b.x)));
            } else {
                let (ka, kb) = (key(a), key(b));
                *edges.entry(if ka < kb { (ka, kb) } else { (kb, ka) }).or_default() += 1;
            }
        }
    }
    let mut segs: Vec<(Vec2, Vec2)> = edges.into_iter().filter(|(_, n)| n % 2 == 1).map(|((a, b), _)| (unkey(a), unkey(b))).collect();
    for (y, spans) in flat {
        segs.extend(odd_cover(&spans).into_iter().map(|(x0, x1)| (Vec2::new(x0, f64::from_bits(y)), Vec2::new(x1, f64::from_bits(y)))));
    }
    chain(segs)
}

/// Closed polylines around the union of the region `tris` covers, where the triangles may overlap
/// (a wide polyline's segment bands and corner wedges, or a band that crosses itself): the
/// triangles are filled again by the non-zero rule ([`crate::fill::triangulate_nonzero_whole`]),
/// so where pieces overlap no edge of one is left inside another. [`fill_outlines`] of `tris`
/// itself when that fill would be left part-done (very large or hostile inputs).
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
        (union, true) => fill_outlines(&union),
        _ => fill_outlines(tris),
    }
}

type Key = (u64, u64);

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
    // Segments at each vertex with a cursor past the used ones, so many segments meeting at one
    // vertex are each examined once rather than from the start on every visit.
    let mut at: HashMap<Key, (Vec<usize>, usize)> = HashMap::new();
    for (i, (a, b)) in segs.iter().enumerate() {
        at.entry(key(*a)).or_default().0.push(i);
        at.entry(key(*b)).or_default().0.push(i);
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
        let mut end = b;
        // Each step uses one segment, so the walk ends within `segs.len()` steps.
        loop {
            let next = at.get_mut(&key(end)).and_then(|(ids, cursor)| {
                while let Some(&i) = ids.get(*cursor) {
                    if !used.get(i).copied().unwrap_or(true) {
                        return Some(i);
                    }
                    *cursor += 1;
                }
                None
            });
            let Some(i) = next else { break };
            let Some(&(p, q)) = segs.get(i) else { break };
            if let Some(u) = used.get_mut(i) {
                *u = true;
            }
            end = if key(p) == key(end) { q } else { p };
            line.push(end);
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

    #[test]
    fn huge_and_hostile_inputs_do_not_panic() {
        assert!(fill_outlines(&[]).is_empty());
        let nan = Vec2::new(f64::NAN, 1.0);
        let _ = fill_outlines(&[nan, Vec2::ZERO, Vec2::new(1.0, 1.0), Vec2::ZERO, Vec2::ZERO]);
        let _ = fill_outlines(&[Vec2::new(f64::INFINITY, 0.0), Vec2::new(-0.0, 0.0), Vec2::new(0.0, -0.0)]);
        let big = vec![Vec2::new(1.0, 2.0); MAX_VERTS + 3];
        assert_eq!(fill_outlines(&big).len(), 1, "falls back to the bounding box");
    }
}
