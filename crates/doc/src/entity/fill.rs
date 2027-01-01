use super::common::Handle;
use super::{Color, Deserialize, PolyVertex, Serialize, Vec2, one};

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
    /// The objects the loop was made from (DXF group 97 count, 330 handles): an associative
    /// hatch re-fills the loop from them when they change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Handle>,
}

impl HatchLoop {
    /// Internal `boundary_flags` bit, never a DXF group 92 bit: the reader sets it when an
    /// elliptic or spline edge was sampled into this loop's vertices. The exact curve is not
    /// retained, so saving the loop as a polyline changes its geometry rather than only how
    /// the boundary is encoded.
    pub const SAMPLED_CURVE: i64 = 1 << 6;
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

impl Gradient {
    /// Turn from [`Self::angle`] to the direction of the gradient's highlight side, matching the
    /// renderer: `-90°` for `HEMISPHERICAL`/`INVHEMISPHERICAL`, `+135°` for off-centre
    /// `SPHERICAL`/`INVSPHERICAL`, and `0` otherwise.
    pub fn highlight_turn(&self) -> f64 {
        let name = self.name.trim().to_ascii_uppercase();
        match name.strip_prefix("INV").unwrap_or(&name) {
            "HEMISPHERICAL" => -std::f64::consts::FRAC_PI_2,
            "SPHERICAL" if !self.centered => 3.0 * std::f64::consts::FRAC_PI_4,
            _ => 0.0,
        }
    }

    /// Angle of this gradient after a reflection whose `rot` is twice the mirror line's angle
    /// (`PI` reflects across the Y axis, `0` across the X axis), so the highlight side mirrors
    /// with the boundary.
    pub fn mirrored_angle(&self, rot: f64) -> f64 {
        cadcraft_geom::norm_angle(rot - self.angle - 2.0 * self.highlight_turn())
    }
}
