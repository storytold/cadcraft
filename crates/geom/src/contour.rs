//! Contour lines of a triangulated surface, cut at every multiple of an interval.
//!
//! Each triangle is a plane, so a level crosses it along one straight segment. A corner at the level
//! itself counts as above it, so every crossed triangle has exactly two crossed edges. The segments
//! join end to end where they cross the same edge, or meet at a corner that is at the level.

use std::collections::HashMap;

use crate::{EPS, Vec2, Vec3};

/// Most levels one call cuts.
pub const MAX_CONTOUR_LEVELS: usize = 5_000;
/// Most triangle crossings one call makes, over all levels.
pub const MAX_CONTOUR_SEGMENTS: usize = 5_000_000;
/// Coordinates past this are not a drawing's, and their differences could overflow.
const MAX_COORD: f64 = 1e100;
/// Past this many intervals from zero, rounding would blur neighbouring levels.
const MAX_STEP: f64 = 1e12;

/// One contour line, seen from above.
#[derive(Clone, Debug, PartialEq)]
pub struct Contour {
    /// Which multiple of the interval the line is at.
    pub step: i64,
    /// Its elevation.
    pub level: f64,
    pub points: Vec<Vec2>,
    /// The line runs back to its first point, which is not repeated.
    pub closed: bool,
}

/// Where a contour crosses a triangle's edge: the edge's two vertices, lower index first, so that
/// both its triangles name it alike, or one vertex twice when the contour passes through it.
type Node = (u32, u32);

/// One contour level.
struct Level {
    height: f64,
    /// How far from `height` still counts as at it: `3.0 * 0.1` is not quite `0.3`.
    slack: f64,
}

impl Level {
    fn new(step: i64, interval: f64) -> Level {
        let height = step as f64 * interval;
        Level { height, slack: height.abs() * 4.0 * f64::EPSILON }
    }
    /// Whether a height is at this level or above it.
    fn is_above(&self, z: f64) -> bool {
        z >= self.height - self.slack
    }
    /// Where the level crosses the edge between two vertices, given with their heights.
    fn node(&self, (a, za): (u32, f64), (b, zb): (u32, f64)) -> Option<Node> {
        let (top, z) = match (self.is_above(za), self.is_above(zb)) {
            (true, false) => (a, za),
            (false, true) => (b, zb),
            _ => return None,
        };
        Some(if z <= self.height + self.slack { (top, top) } else { (a.min(b), a.max(b)) })
    }
}

/// The contours of the surface `triangles` make over `vertices`, at every multiple of `interval`,
/// lowest first. Triangles that repeat another, name a vertex twice or name one that is missing or
/// not finite are left out.
///
/// A flat area at a level is outlined where the surface falls away from it, not where it rises.
pub fn contours(vertices: &[Vec3], triangles: &[[u32; 3]], interval: f64) -> Result<Vec<Contour>, &'static str> {
    if !(interval.is_finite() && interval > 0.0) {
        return Err("the contour interval must be a positive number");
    }
    let vertex = |i: u32| vertices.get(i as usize).copied().filter(|v| [v.x, v.y, v.z].iter().all(|c| c.is_finite() && c.abs() < MAX_COORD));
    let mut faces: Vec<([u32; 3], f64, f64)> = Vec::with_capacity(triangles.len());
    let (mut lowest, mut highest) = (f64::INFINITY, f64::NEG_INFINITY);
    for t in triangles {
        let mut t = *t;
        t.sort_unstable();
        let [a, b, c] = t;
        let (Some(va), Some(vb), Some(vc)) = (vertex(a), vertex(b), vertex(c)) else { continue };
        if a == b || b == c {
            continue;
        }
        let (lo, hi) = (va.z.min(vb.z).min(vc.z), va.z.max(vb.z).max(vc.z));
        (lowest, highest) = (lowest.min(lo), highest.max(hi));
        faces.push((t, lo, hi));
    }
    if faces.is_empty() {
        return Ok(Vec::new());
    }
    let (first, last) = ((lowest / interval).floor(), (highest / interval).ceil());
    if !(first.abs() < MAX_STEP && last.abs() < MAX_STEP) || last - first > MAX_CONTOUR_LEVELS as f64 {
        return Err("too many contour levels; use a larger interval");
    }
    faces.sort_unstable_by_key(|f| f.0);
    faces.dedup_by_key(|f| f.0);

    let mut crossings: Vec<(i64, Node, Node)> = Vec::new();
    for ([a, b, c], lo, hi) in faces {
        for step in (lo / interval).floor() as i64..=(hi / interval).ceil() as i64 {
            let level = Level::new(step, interval);
            if level.is_above(lo) || !level.is_above(hi) {
                continue;
            }
            let height = |i: u32| vertex(i).map_or(f64::NAN, |v| v.z);
            let mut cut = [(a, b), (b, c), (a, c)].into_iter().filter_map(|(i, j)| level.node((i, height(i)), (j, height(j))));
            let (Some(p), Some(q)) = (cut.next(), cut.next()) else { continue };
            // A triangle that only touches the level at a corner adds nothing to its line.
            if p == q {
                continue;
            }
            if crossings.len() >= MAX_CONTOUR_SEGMENTS {
                return Err("too many contour segments; use a larger interval");
            }
            crossings.push((step, p.min(q), p.max(q)));
        }
    }
    // Both triangles of a ridge at the level give the same segment along it.
    crossings.sort_unstable();
    crossings.dedup();
    let point = |(a, b): Node, level: f64| {
        let (a, b) = (vertex(a)?, vertex(b)?);
        Some(if a.z == b.z { a.xy() } else { a.xy().lerp(b.xy(), ((level - a.z) / (b.z - a.z)).clamp(0.0, 1.0)) })
    };
    let mut out = Vec::new();
    for at_level in crossings.chunk_by(|a, b| a.0 == b.0) {
        let Some(&(step, ..)) = at_level.first() else { continue };
        let level = Level::new(step, interval).height;
        for (nodes, closed) in chains(at_level) {
            let mut points: Vec<Vec2> = Vec::with_capacity(nodes.len());
            for p in nodes.into_iter().filter_map(|n| point(n, level)) {
                if points.last().is_none_or(|q| !q.near(p, EPS)) {
                    points.push(p);
                }
            }
            if closed && points.len() > 1 && points.first().zip(points.last()).is_some_and(|(a, b)| a.near(*b, EPS)) {
                points.pop();
            }
            if points.len() > 1 {
                out.push(Contour { step, level, closed: closed && points.len() > 2, points });
            }
        }
    }
    Ok(out)
}

/// The crossings of one level joined into runs of nodes, each with whether it closes on itself.
fn chains(crossings: &[(i64, Node, Node)]) -> Vec<(Vec<Node>, bool)> {
    let mut at: HashMap<Node, Vec<usize>> = HashMap::with_capacity(crossings.len());
    for (i, (_, a, b)) in crossings.iter().enumerate() {
        at.entry(*a).or_default().push(i);
        at.entry(*b).or_default().push(i);
    }
    let mut used = vec![false; crossings.len()];
    let mut out = Vec::new();
    for (i, &(_, start, end)) in crossings.iter().enumerate() {
        if used.get(i) != Some(&false) {
            continue;
        }
        let mut run = vec![start, end];
        if let Some(u) = used.get_mut(i) {
            *u = true;
        }
        // On from its end, then back from its start.
        for _ in 0..2 {
            while let Some(&tail) = run.last() {
                // Each crossing is taken off a node's list once, however many triangles meet there.
                let Some(next) = at.get_mut(&tail).and_then(Vec::pop) else { break };
                let Some(u) = used.get_mut(next).filter(|u| !**u) else { continue };
                *u = true;
                if let Some(&(_, p, q)) = crossings.get(next) {
                    run.push(if p == tail { q } else { p });
                }
            }
            run.reverse();
        }
        let closed = run.len() > 3 && run.first() == run.last();
        out.push((run, closed));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An `n` × `n` grid of unit squares, two triangles each, over heights `z(x, y)`, far from the
    /// origin as survey coordinates are.
    fn surface(n: u32, z: impl Fn(f64, f64) -> f64) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let w = n + 1;
        let vertices = (0..w * w).map(|i| (f64::from(i % w), f64::from(i / w))).map(|(x, y)| Vec3::new(x + 7e5, y + 4e6, z(x, y))).collect();
        let squares = (0..n * n).map(|i| i / n * w + i % n);
        (vertices, squares.flat_map(|a| [[a, a + 1, a + w + 1], [a, a + w + 1, a + w]]).collect())
    }

    #[test]
    fn a_slope_gives_one_unbroken_line_per_level_at_its_height() {
        let (v, t) = surface(12, |x, y| x + 0.25 * y);
        // Whole levels run exactly through vertices of this surface.
        let lines = contours(&v, &t, 1.0).unwrap();
        assert!(lines.windows(2).all(|w| w[0].step < w[1].step), "one line per level, in order");
        assert!(lines.len() > 10);
        for c in &lines {
            assert!(!c.closed);
            assert!(c.points.iter().all(|p| ((p.x - 7e5) + 0.25 * (p.y - 4e6) - c.level).abs() < 1e-6), "level {}", c.level);
        }
    }

    #[test]
    fn a_hill_gives_nested_closed_loops() {
        let (v, t) = surface(20, |x, y| 10.0 - (x - 10.0).hypot(y - 10.0));
        let area = |c: &Contour| crate::shoelace(&c.points).abs();
        let loops: Vec<Contour> = contours(&v, &t, 0.7).unwrap().into_iter().filter(|c| c.level > 0.5).collect();
        assert!(loops.len() > 5);
        assert!(loops.iter().all(|c| c.closed));
        assert!(loops.windows(2).all(|w| area(&w[0]) > area(&w[1])), "higher loops are smaller");
    }

    #[test]
    fn a_level_through_a_flat_top_outlines_it_once() {
        let (v, t) = surface(10, |x, y| if (3.0..=7.0).contains(&x) && (3.0..=7.0).contains(&y) { 5.0 } else { 4.5 });
        let lines = contours(&v, &t, 5.0).unwrap();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].closed);
        assert!((crate::shoelace(&lines[0].points).abs() - 16.0).abs() < 1e-6);
    }

    #[test]
    fn a_ridge_at_a_level_is_drawn_once() {
        let v = [(0.0, 0.0, 1.0), (10.0, 0.0, 1.0), (0.0, -10.0, 0.0), (0.0, 10.0, 0.0)].map(|(x, y, z)| Vec3::new(x, y, z));
        let lines = contours(&v, &[[0, 1, 2], [0, 1, 3]], 1.0).unwrap();
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].closed && lines[0].points.len() == 2);
    }

    #[test]
    fn a_vertex_at_a_level_but_for_rounding_is_at_it() {
        // 3.0 * 0.1 is a little more than 0.3.
        let v = [(0.0, 0.0, 0.3), (10.0, 0.0, 0.3), (0.0, 10.0, 0.0)].map(|(x, y, z)| Vec3::new(x, y, z));
        let lines = contours(&v, &[[0, 1, 2]], 0.1).unwrap();
        assert!(lines.last().unwrap().points.iter().all(|p| p.y == 0.0), "the top edge");
    }

    #[test]
    fn an_interval_far_larger_than_the_surface_keeps_the_zero_contour() {
        let v = [(0.0, 0.0, -1.0), (10.0, 0.0, 1.0), (0.0, 10.0, -1.0)].map(|(x, y, z)| Vec3::new(x, y, z));
        let lines = contours(&v, &[[0, 1, 2]], 1e12).unwrap();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].level == 0.0 && lines[0].points.iter().all(|p| (p.x - 5.0).abs() < 1e-9));
    }

    #[test]
    fn many_triangles_on_one_edge_are_joined_without_rescanning() {
        // Fins around one shared edge, all crossed there.
        let n = 200_000u32;
        let mut v = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 3.0)];
        v.extend((0..n).map(|i| Vec3::new(1.0 + f64::from(i), 1.0, 0.0)));
        let t: Vec<[u32; 3]> = (0..n).map(|i| [0, 1, i + 2]).collect();
        let lines = contours(&v, &t, 2.0).unwrap();
        assert_eq!(lines.iter().map(|c| c.points.len() - 1 + usize::from(c.closed)).sum::<usize>(), n as usize, "every crossing once");
    }

    #[test]
    fn repeated_and_reversed_triangles_change_nothing() {
        let (v, mut t) = surface(8, |x, y| (x * 0.9).sin() + y * 0.3);
        let once = contours(&v, &t, 0.25).unwrap();
        t.extend(t.clone().into_iter().map(|[a, b, c]| [c, b, a]));
        assert_eq!(contours(&v, &t, 0.25).unwrap(), once);
    }

    #[test]
    fn hostile_input_is_refused_or_left_out() {
        let (mut v, mut t) = surface(2, |x, y| x + y);
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e-300, 1e-9] {
            assert!(contours(&v, &t, bad).is_err(), "{bad}");
        }
        let good = contours(&v, &t, 1.0).unwrap();
        let n = v.len() as u32;
        v.extend([Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(0.0, 0.0, f64::INFINITY), Vec3::new(0.0, 0.0, f64::MAX)]);
        t.extend([[0, 1, n], [0, 1, n + 1], [0, 1, n + 2], [0, 1, u32::MAX], [0, 0, 1], [2, 2, 2]]);
        assert_eq!(contours(&v, &t, 1.0).unwrap(), good);
        assert!(contours(&[], &[[0, 1, 2]], 1.0).unwrap().is_empty());
    }
}
