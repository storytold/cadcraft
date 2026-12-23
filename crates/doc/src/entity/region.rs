//! Regions (REGION): a closed planar area bounded by loops of lines and arcs. Outer loops add
//! area, island loops (holes) take it away; loops don't cross.

use cadcraft_geom::bool2d::LoopQuery;
use cadcraft_geom::{Bounds2, PolyVertex, Polyline, Segment, Vec2};
use serde::{Deserialize, Serialize};

use super::HatchLoop;

/// Most loops one region has (hostile files and edits).
pub const MAX_REGION_LOOPS: usize = 10_000;

/// Most polygon edges [`Region::renest`] tests, over all its point-in-loop tests.
pub const MAX_RENEST_EDGE_VISITS: usize = 50_000_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Region {
    /// Closed loops with bulges; `outer` false for islands.
    pub loops: Vec<HatchLoop>,
}

/// Area properties of a region (MASSPROP), in drawing units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RegionProps {
    pub area: f64,
    pub perimeter: f64,
    pub bounds: Bounds2,
    pub centroid: Vec2,
    /// ∫y² dA and ∫x² dA about the origin.
    pub ixx: f64,
    pub iyy: f64,
    /// ∫xy dA about the origin.
    pub ixy: f64,
    /// The same three about the centroid.
    pub centroid_moments: [f64; 3],
}

impl Region {
    /// A region bounded by one closed loop.
    pub fn from_loop(vertices: Vec<PolyVertex>) -> Region {
        Region { loops: vec![HatchLoop { vertices, outer: true, boundary_flags: None, open: false, sources: Vec::new() }] }
    }

    pub fn polylines(&self) -> Vec<Polyline> {
        self.loops.iter().map(|l| Polyline { vertices: l.vertices.clone(), closed: true }).collect()
    }

    /// The boundary: every loop's lines and arcs.
    pub fn segments(&self) -> Vec<Segment> {
        self.polylines().iter().flat_map(Polyline::segments).collect()
    }

    /// Each loop as points, arcs within `tol`.
    pub fn tessellate(&self, tol: f64) -> Vec<Vec<Vec2>> {
        self.polylines().iter().map(|p| p.tessellate(tol)).collect()
    }

    pub fn bounds(&self) -> Bounds2 {
        self.polylines().iter().fold(Bounds2::EMPTY, |b, p| b.union(&p.bounds()))
    }

    /// Outer loops' area less the islands'.
    pub fn area(&self) -> f64 {
        self.loops.iter().map(|l| Polyline { vertices: l.vertices.clone(), closed: true }.area().abs() * if l.outer { 1.0 } else { -1.0 }).sum()
    }

    pub fn perimeter(&self) -> f64 {
        self.polylines().iter().map(Polyline::len).sum()
    }

    /// Whether `p` lies inside the region (exact line+arc even-odd containment).
    pub fn contains(&self, p: Vec2) -> bool {
        cadcraft_geom::bool2d::point_in_loops(&self.polylines(), p)
    }

    /// Set each loop's `outer` flag from how deeply other loops enclose it using exact line+arc
    /// containment: an even depth is an outer loop, odd an island. `false`, with the flags left as
    /// they were, when that takes more than [`MAX_RENEST_EDGE_VISITS`] edge tests.
    #[must_use]
    pub fn renest(&mut self) -> bool {
        let polys = self.polylines();
        let queries: Vec<LoopQuery> = polys.iter().map(LoopQuery::new).collect();
        let mut visits = 0usize;
        let mut depth = Vec::with_capacity(queries.len());
        for (i, qi) in queries.iter().enumerate() {
            let candidates = qi.probe_candidates();
            if candidates.is_empty() {
                depth.push(0);
                continue;
            }
            let mut d = 0;
            for (j, qj) in queries.iter().enumerate() {
                if j == i {
                    continue;
                }
                let bb = qj.bounds();
                let tol = (bb.width().max(bb.height()) * 1e-9).max(1e-9);
                let mut resolved: Option<bool> = None;
                let mut charged = false;
                for &p in candidates {
                    if !bb.is_empty() && !bb.expand(tol).contains(p) {
                        resolved = Some(false);
                        break;
                    }
                    if !charged {
                        charged = true;
                        visits = visits.saturating_add(qj.seg_count());
                        if visits > MAX_RENEST_EDGE_VISITS {
                            return false;
                        }
                    }
                    let Ok(strict) = qj.contains_strict_counted(p, tol, &mut visits, MAX_RENEST_EDGE_VISITS) else {
                        return false;
                    };
                    if strict.is_some() {
                        resolved = strict;
                        break;
                    }
                }
                let inside = match resolved {
                    Some(v) => v,
                    None => candidates.first().is_some_and(|&p0| qj.contains(p0)),
                };
                if inside {
                    d += 1;
                }
            }
            depth.push(d);
        }
        for (l, d) in self.loops.iter_mut().zip(depth) {
            l.outer = d % 2 == 0;
            // Keep the stored External (1) bit in step for in-memory/JSON
            // consistency: the writer derives it from `outer` at write either
            // way, so a stale bit would only misreport in the model.
            if let Some(f) = &mut l.boundary_flags {
                *f = (*f & !1) | i64::from(l.outer);
            }
        }
        true
    }

    /// Exact analytical area, perimeter, bounding box, centroid and second moments (outer loops
    /// counted counter-clockwise, islands clockwise).
    pub fn props(&self) -> RegionProps {
        let b = self.bounds();
        let origin = if b.is_empty() { Vec2::ZERO } else { b.min };
        let (mut a, mut mx, mut my, mut ixx_o, mut iyy_o, mut ixy_o) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        for l in &self.loops {
            let poly = Polyline { vertices: l.vertices.clone(), closed: true };
            let m = poly.moments(origin);
            // Outer loops add, islands subtract, whatever way they run.
            let flip = if (m.area >= 0.0) == l.outer { 1.0 } else { -1.0 };
            a += m.area * flip;
            mx += m.mx * flip;
            my += m.my * flip;
            ixx_o += m.ixx * flip;
            iyy_o += m.iyy * flip;
            ixy_o += m.ixy * flip;
        }
        let (c_loc, c) = if a.abs() > 1e-300 {
            let loc = Vec2::new(my / a, mx / a);
            (loc, origin + loc)
        } else {
            (Vec2::ZERO, Vec2::ZERO)
        };
        let centroid_moments = [ixx_o - a * c_loc.y * c_loc.y, iyy_o - a * c_loc.x * c_loc.x, ixy_o - a * c_loc.x * c_loc.y];
        let ixx = ixx_o + 2.0 * origin.y * mx + origin.y * origin.y * a;
        let iyy = iyy_o + 2.0 * origin.x * my + origin.x * origin.x * a;
        let ixy = ixy_o + origin.x * mx + origin.y * my + origin.x * origin.y * a;
        RegionProps { area: self.area(), perimeter: self.perimeter(), bounds: b, centroid: c, ixx, iyy, ixy, centroid_moments }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(c: f64, half: f64, n: usize, outer: bool) -> HatchLoop {
        // `n` vertices along the bottom edge, then the other three corners.
        let mut vertices: Vec<PolyVertex> =
            (0..n).map(|k| PolyVertex::new(Vec2::new(c - half + 2.0 * half * k as f64 / n as f64, c - half))).collect();
        vertices.extend([Vec2::new(c + half, c - half), Vec2::new(c + half, c + half), Vec2::new(c - half, c + half)].map(PolyVertex::new));
        HatchLoop { vertices, outer, boundary_flags: None, open: false, sources: Vec::new() }
    }

    #[test]
    fn renest_sets_depth_parity_and_skips_loops_far_away() {
        // Three nested squares, and one beside them.
        let mut r =
            Region { loops: vec![square(0.0, 3.0, 1, false), square(0.0, 2.0, 1, false), square(0.0, 1.0, 1, false), square(10.0, 1.0, 1, false)] };
        assert!(r.renest());
        assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, false, true, true]);
    }

    #[test]
    fn renest_of_many_large_nested_loops_stops_at_its_budget() {
        // Concentric loops of many vertices each: each probe is inside the box of every larger
        // loop (about loops² / 2 pairs), so each of those tests is a full polygon scan.
        let loops = 300;
        let n = 3 * MAX_RENEST_EDGE_VISITS / (loops * loops);
        let mut r = Region { loops: (0..loops).map(|i| square(0.0, 1.0 + i as f64, n, false)).collect() };
        let before = r.clone();
        assert!(!r.renest());
        assert_eq!(r, before, "flags left as they were");
    }

    #[test]
    fn props_at_large_coordinates_keep_exact_centroid_moments() {
        let shift = Vec2::new(1_000_000.0, 2_000_000.0);
        let r = 2.0_f64;
        let reg =
            Region::from_loop(vec![PolyVertex::with_bulge(shift + Vec2::new(r, 0.0), 1.0), PolyVertex::with_bulge(shift + Vec2::new(-r, 0.0), 1.0)]);
        let p = reg.props();
        assert!((p.area - std::f64::consts::PI * r * r).abs() < 1e-11);
        assert!(p.centroid.near(shift, 1e-9));
        let expected_i = std::f64::consts::PI * r.powi(4) / 4.0;
        assert!((p.centroid_moments[0] - expected_i).abs() < 1e-8);
        assert!((p.centroid_moments[1] - expected_i).abs() < 1e-8);
        assert!(p.centroid_moments[2].abs() < 1e-8);
    }

    #[test]
    fn zero_area_collinear_region_keeps_origin_centroid_fallback() {
        let mut reg =
            Region::from_loop(vec![PolyVertex::new(Vec2::new(1.0, 1.0)), PolyVertex::new(Vec2::new(2.0, 1.0)), PolyVertex::new(Vec2::new(3.0, 1.0))]);
        assert!(reg.renest());
        let p = reg.props();
        assert_eq!(p.area, 0.0);
        assert_eq!(p.centroid, Vec2::ZERO);
    }

    #[test]
    fn renest_treats_internally_tangent_circle_with_boundary_midpoint_as_island() {
        // Outer circle R=5 at (0,0), inner circle R=2 at (3,0) tangent at (5,0).
        // Construct inner circle starting at (3, 2) -> (3, -2) so its first arc midpoint lies on (5,0).
        let outer = HatchLoop {
            vertices: vec![PolyVertex::with_bulge(Vec2::new(5.0, 0.0), 1.0), PolyVertex::with_bulge(Vec2::new(-5.0, 0.0), 1.0)],
            outer: false,
            boundary_flags: None,
            open: false,
            sources: Vec::new(),
        };
        let inner = HatchLoop {
            vertices: vec![PolyVertex::with_bulge(Vec2::new(3.0, 2.0), -1.0), PolyVertex::with_bulge(Vec2::new(3.0, -2.0), -1.0)],
            outer: false,
            boundary_flags: None,
            open: false,
            sources: Vec::new(),
        };
        let mut reg = Region { loops: vec![outer, inner] };
        assert!(reg.renest());
        assert_eq!(reg.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, false]);
        assert!((reg.props().area - 21.0 * std::f64::consts::PI).abs() < 1e-9);
    }
}
