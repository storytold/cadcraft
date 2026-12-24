use super::common::Handle;
use super::{Color, Deserialize, Mat3, PolyVertex, Polyline, Serialize, Vec2, one};

/// A hatch boundary loop: closed polyline with bulges.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HatchLoop {
    pub vertices: Vec<PolyVertex>,
    #[serde(default)]
    pub outer: bool,
    /// DXF group 92 bits as read, except Derived (4) cleared when the hatch's pixel
    /// size (group 47) was not read with it (AutoCAD rejects the bit without one,
    /// observed #3664; the writer clears it too, #3972). At write the writer sets
    /// Polyline (2) and derives External (1) from `outer`. The internal
    /// [`Self::SAMPLED_CURVE`] bit may also be set (see there); the writer never writes it.
    /// None uses the flags of a locally created loop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary_flags: Option<i64>,
    /// The file stored the loop as a polyline that isn't closed (group 73 = 0): it has no side
    /// from its last point back to its first ([`HatchLoop::encloses`]), and a save must not close it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// The objects the loop was made from (DXF group 97 count, 330 handles): an associative
    /// hatch re-fills the loop from them when they change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Handle>,
}

impl HatchLoop {
    /// Whether the loop bounds an area: a path stored as open does only when its last point
    /// repeats its first.
    pub fn encloses(&self) -> bool {
        !self.open || matches!(self.vertices.as_slice(), [a, .., b] if a.p.near(b.p, 1e-9))
    }

    /// Internal `boundary_flags` bit, never a DXF group 92 bit: the reader sets it when an
    /// elliptic or spline edge was sampled into this loop's vertices. The exact curve is not
    /// retained, so saving the loop as a polyline changes its geometry rather than only how
    /// the boundary is encoded.
    pub const SAMPLED_CURVE: i64 = 1 << 6;

    /// The corners of the closed boundary: a path stored as open draws its last side by repeating
    /// its first point, which a closed one doesn't.
    pub fn corners(&self) -> &[PolyVertex] {
        match self.vertices.as_slice() {
            [first, .., last] if self.open && first.p.near(last.p, 1e-9) => &self.vertices[..self.vertices.len() - 1],
            all => all,
        }
    }

    /// The loop as a path of one edge, which [`HatchOpenLoop::moves_from`] and
    /// [`HatchOpenLoop::transform`] take.
    pub fn as_path(&self) -> HatchOpenLoop {
        HatchOpenLoop { edges: vec![self.vertices.clone()], polyline: Some(!self.open), boundary_flags: 0, sources: self.sources.clone() }
    }

    /// Move a loop stored as open as it is, instead of filling it again from its objects (closed).
    pub fn transform_open(&mut self, m: &Mat3) {
        let mut path = self.as_path();
        path.transform(m);
        self.vertices = path.edges.into_iter().flatten().collect();
    }
}

/// A boundary path stored as not closed (DXF group 92 bit 32): its edges are out of order or
/// don't meet. It encloses nothing, so it is neither filled nor measured, but pattern lines run
/// between its sides. It is kept edge by edge for the next save, without which the hatch would
/// lose it (and with its only path, itself).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HatchOpenLoop {
    /// Each edge's points in the file's order: two for a line or an arc (a bulge), three for a
    /// full circle, more for a curve read as chords. A polyline path is one edge.
    pub edges: Vec<Vec<PolyVertex>>,
    /// The closed flag (group 73) of a path stored as a polyline; `None` for a path of edges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polyline: Option<bool>,
    /// Group 92 as read, as in [`HatchLoop::boundary_flags`].
    pub boundary_flags: i64,
    /// The objects the path was made from (group 97 count, 330 handles).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Handle>,
}

impl HatchOpenLoop {
    /// The path's stored sides, edge by edge.
    pub fn sides(&self) -> impl Iterator<Item = Polyline> + '_ {
        self.edges.iter().map(|e| Polyline { vertices: e.clone(), closed: self.polyline == Some(true) })
    }

    /// Move the path with its hatch. An arc stays one, unless `m` would distort it (unequal
    /// factors): then it is kept as chords.
    pub fn transform(&mut self, m: &Mat3) {
        if m.similarity_scale().is_none() {
            self.flatten();
        }
        let mirror = m.is_mirroring();
        for v in self.edges.iter_mut().flatten() {
            v.p = m.apply(v.p);
            if mirror {
                v.bulge = -v.bulge;
            }
        }
    }

    /// The moves, turns, mirrorings and uniform scales that make `prev` this path; none when it
    /// was changed any other way. A straight path has more than one: both ways round it.
    pub fn moves_from(&self, prev: &HatchOpenLoop) -> Vec<Mat3> {
        // Closed or opened, it has a side more or less.
        if (self.polyline == Some(true)) != (prev.polyline == Some(true)) {
            return Vec::new();
        }
        if self.edges.len() != prev.edges.len() || self.edges.iter().zip(&prev.edges).any(|(a, b)| a.len() != b.len()) {
            return Vec::new();
        }
        let pairs = || prev.edges.iter().flatten().zip(self.edges.iter().flatten());
        let Some((a, b)) = pairs().next().map(|(a, b)| (a.p, b.p)) else { return vec![Mat3::IDENTITY] };
        let mut ways = vec![Mat3::translate(b - a)];
        // The point farthest from the first one gives the turn and the scale.
        let far = pairs().map(|(p, q)| (p.p - a, q.p - b)).max_by(|x, y| x.0.len().total_cmp(&y.0.len()));
        if let Some((u, v)) = far.filter(|(u, _)| u.len() > 1e-9) {
            let n = u.dot(u);
            let about = |m: Mat3| {
                let e = b - m.apply_vec(a);
                Mat3 { e: e.x, f: e.y, ..m }
            };
            let (c, s) = (u.dot(v) / n, u.cross(v) / n);
            ways.push(about(Mat3 { a: c, b: s, c: -s, d: c, e: 0.0, f: 0.0 }));
            let (c, s) = ((u.x * v.x - u.y * v.y) / n, (u.x * v.y + u.y * v.x) / n);
            ways.push(about(Mat3 { a: c, b: s, c: s, d: -c, e: 0.0, f: 0.0 }));
        }
        ways.retain(|m| {
            let turn = if m.is_mirroring() { -1.0 } else { 1.0 };
            pairs().all(|(p, q)| m.apply(p.p).near(q.p, 1e-6) && (p.bulge * turn - q.bulge).abs() <= 1e-9)
        });
        ways
    }

    /// Turn each arc into chords within a thousandth of its size, up to a million points.
    fn flatten(&mut self) {
        const MAX_POINTS: usize = 1_000_000;
        let closed = self.polyline == Some(true);
        let mut left = MAX_POINTS;
        for edge in self.edges.iter_mut().filter(|e| e.iter().any(|v| v.bulge != 0.0)) {
            let mut out = Vec::with_capacity(edge.len());
            for (i, v) in edge.iter().enumerate() {
                let next = edge.get(i + 1).or_else(|| edge.first().filter(|_| closed));
                out.push(PolyVertex { bulge: 0.0, ..*v });
                let Some(w) = next.filter(|_| v.bulge != 0.0 && left > 0) else { continue };
                let arc = cadcraft_geom::Polyline { vertices: vec![*v, PolyVertex::new(w.p)], closed: false };
                let b = arc.bounds();
                let size = (b.max - b.min).len();
                let points = arc.tessellate(if size.is_finite() && size > 0.0 { size * 1e-3 } else { 1e-6 });
                let between = points.get(1..points.len().saturating_sub(1)).unwrap_or(&[]);
                left = left.saturating_sub(between.len());
                out.extend(between.iter().map(|p| PolyVertex::new(*p)));
            }
            *edge = out;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hatch {
    pub pattern: String,
    pub solid: bool,
    pub loops: Vec<HatchLoop>,
    #[serde(default = "one")]
    pub scale: f64,
    #[serde(default)]
    pub angle: f64,
    #[serde(default)]
    pub associative: bool,
    /// 0 normal (odd parity), 1 outer, 2 ignore.
    #[serde(default)]
    pub style: u8,
    #[serde(default)]
    pub elevation: f64,
    /// Gradient fill: name + second colour.
    #[serde(default)]
    pub gradient: Option<Gradient>,
    #[serde(default)]
    pub origin: Vec2,
    #[serde(default)]
    pub background: Option<Color>,
    /// The pattern's line families as a file defined them, for a pattern that isn't in the
    /// standard library (unit scale and angle, like the library's; empty otherwise).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pattern_lines: Vec<crate::library::PatternLine>,
    /// Pixel size (DXF group 47) of a boundary derived from seed points. Written, with the
    /// derived path bit, only when a positive size was read. A missing size leaves the bit off:
    /// AutoCAD rejects the bit with no size (observed, #3664), and a stand-in size
    /// draws a pattern fill solid (#3972).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_size: Option<f64>,
    /// Boundary paths that enclose nothing: kept for the next save, and sides for pattern lines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_loops: Vec<HatchOpenLoop>,
}

impl Hatch {
    /// Link the open paths of a copy to the copies of their objects, each to all of them or to none:
    /// the old handles may be those of other objects where the copy goes.
    pub fn relink_open_paths(&mut self, copies: &std::collections::HashMap<Handle, Handle>) {
        if self.open_loops.iter().all(|l| l.sources.is_empty()) {
            return;
        }
        for l in &mut self.open_loops {
            l.sources = l.sources.iter().map(|s| copies.get(s).copied()).collect::<Option<_>>().unwrap_or_default();
        }
        let sources = self.loops.iter().map(|l| &l.sources).chain(self.open_loops.iter().map(|l| &l.sources));
        self.associative &= sources.into_iter().any(|s| !s.is_empty());
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Gradient {
    pub name: String,
    pub color1: Color,
    pub color2: Color,
    #[serde(default)]
    pub angle: f64,
    #[serde(default)]
    pub centered: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(points: &[(f64, f64)], polyline: Option<bool>) -> HatchOpenLoop {
        let edge = points.iter().map(|&(x, y)| PolyVertex::new(Vec2::new(x, y))).collect();
        HatchOpenLoop { edges: vec![edge], polyline, boundary_flags: 33, sources: Vec::new() }
    }

    #[test]
    fn a_path_closed_or_opened_is_not_the_same_path_moved() {
        let corner = [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0)];
        let (open, closed) = (path(&corner, Some(false)), path(&corner, Some(true)));
        assert!(closed.moves_from(&open).is_empty() && open.moves_from(&closed).is_empty());
        assert!(closed.moves_from(&closed).contains(&Mat3::IDENTITY));
    }

    /// A straight path mirrored about itself has the same points; one with a corner hasn't.
    #[test]
    fn an_unchanged_straight_path_may_have_been_mirrored() {
        let straight = path(&[(20.0, 0.0), (20.0, 10.0)], None);
        let ways = straight.moves_from(&straight);
        assert!(ways.contains(&Mat3::IDENTITY) && ways.iter().any(Mat3::is_mirroring), "{ways:?}");
        let corner = path(&[(0.0, 0.0), (2.0, 0.0), (2.0, 2.0)], None);
        assert!(!corner.moves_from(&corner).iter().any(Mat3::is_mirroring));
    }

    /// A hatch that isn't filled has its grip in the middle of its open paths, not at 0,0.
    #[test]
    fn a_hatch_of_open_paths_only_has_its_grip_among_them() {
        let mut h = Hatch {
            pattern: "SOLID".into(),
            solid: true,
            loops: Vec::new(),
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: Vec::new(),
            pixel_size: None,
            open_loops: vec![path(&[(20.0, 0.0), (20.0, 10.0)], None), path(&[(30.0, 0.0), (40.0, 0.0)], None)],
        };
        assert_eq!(crate::EntityKind::Hatch(h.clone()).grips(), [Vec2::new(30.0, 5.0)]);
        // A filled one has it in the middle of what is filled.
        let square = [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y)));
        h.loops = vec![HatchLoop { vertices: square.to_vec(), outer: true, boundary_flags: None, open: false, sources: Vec::new() }];
        assert_eq!(crate::EntityKind::Hatch(h).grips(), [Vec2::new(1.0, 1.0)]);
    }
}
