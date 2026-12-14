use super::common::Handle;
use super::{Color, Deserialize, PolyVertex, Serialize, Vec2, one};

/// A hatch boundary loop: closed polyline with bulges.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HatchLoop {
    pub vertices: Vec<PolyVertex>,
    #[serde(default)]
    pub outer: bool,
    /// DXF group 92 bits as written: Textbox (8) and Outermost (16) as read, External (1)
    /// derived from `outer` at write, Polyline (2) set (the loop's vertices are a polyline
    /// either way). Derived (4) is kept as read only when the hatch's pixel size (group 47)
    /// was read with it; without one it is cleared, AutoCAD having been observed
    /// to reject the bit (#3664, #3972).
    /// None uses the flags of a locally created loop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary_flags: Option<i64>,
    /// The objects the loop was made from (DXF group 97 count, 330 handles): an associative
    /// hatch re-fills the loop from them when they change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Handle>,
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
