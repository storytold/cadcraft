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
    /// Polyline (2) and derives External (1) from `outer`.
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

    /// Move the path with its hatch. An arc stays one, so a non-uniform scale is only right for
    /// straight edges.
    pub fn transform(&mut self, m: &Mat3) {
        let mirror = m.is_mirroring();
        for v in self.edges.iter_mut().flatten() {
            v.p = m.apply(v.p);
            if mirror {
                v.bulge = -v.bulge;
            }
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
