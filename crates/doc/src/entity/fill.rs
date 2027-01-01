use super::common::Handle;
use super::{Color, Deserialize, Mat3, PolyVertex, Serialize, Vec2, one};
use crate::library;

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
    /// standard library (unit scale and angle, like the library's; empty otherwise). A library
    /// pattern has them too once read from a file, or mirrored or stretched with a block.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pattern_lines: Vec<crate::library::PatternLine>,
    /// Pixel size (DXF group 47) of a boundary derived from seed points. Written, with the
    /// derived path bit, only when a positive size was read. A missing size leaves the bit off:
    /// AutoCAD rejects the bit with no size (observed, #3664), and a stand-in size
    /// draws a pattern fill solid (#3972).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_size: Option<f64>,
}

impl Hatch {
    /// Whether a hatch's angle and scale alone hold what `m` does to its pattern's lines: not a
    /// mirror or an uneven scale, which change the line families themselves.
    pub fn angle_and_scale_hold(m: &Mat3) -> bool {
        m.similarity_scale().is_some() && !m.is_mirroring()
    }

    /// Before `m` is applied: give a pattern fill that has no line families of its own the ones it
    /// draws in `d`, when its angle and scale can't hold what `m` does to them (a mirror or an
    /// uneven scale).
    pub fn keep_lines_for(&mut self, d: &crate::Drawing, m: &Mat3) {
        let solid = self.solid || self.gradient.is_some() || self.pattern.eq_ignore_ascii_case("SOLID");
        if !solid && !Self::angle_and_scale_hold(m) && self.pattern_lines.is_empty() {
            self.pattern_lines = library::drawn_lines(d, &self.pattern);
        }
    }

    /// Take the hatch's own line families through `m`, once the hatch has its new angle and scale;
    /// `was` holds the ones before.
    pub(super) fn transform_lines(&mut self, m: &Mat3, was: (f64, f64)) {
        if m.similarity_scale().is_none() {
            self.stretch_lines(m, was);
        } else if m.is_mirroring() {
            // A line family turns and scales with the hatch by itself, as its angle and offset are
            // kept from the hatch's. A mirror reflects each family in the hatch's own frame, then:
            // its angle is negated, and the y part of its base point and offset with it, whatever
            // the mirror line, as the hatch's angle carries the reflection of the frame.
            for l in &mut self.pattern_lines {
                l.angle = -l.angle;
                l.origin.1 = -l.origin.1;
                l.delta.1 = -l.delta.1;
            }
        }
    }

    /// [`Self::transform_lines`] for an uneven scale, which turns each family by its own angle and
    /// scales its dashes and spacing by its own factors: every family is placed as it was drawn,
    /// moved by `m`, and kept again from the hatch's new angle and scale.
    fn stretch_lines(&mut self, m: &Mat3, (angle, scale): (f64, f64)) {
        let from = library::effective_hatch_pattern_scale(scale);
        // Per family: its base point from the hatch origin, what a unit along its lines becomes,
        // and the step to its next line.
        let moved: Vec<(Vec2, Vec2, Vec2)> = self
            .pattern_lines
            .iter()
            .map(|l| {
                let dir = l.angle.to_radians() + angle;
                let base = Vec2::new(l.origin.0, l.origin.1).rotate(angle) * from;
                let step = Vec2::new(l.delta.0, l.delta.1).rotate(dir) * from;
                (m.apply_vec(base), m.apply_vec(Vec2::from_angle(dir)), m.apply_vec(step))
            })
            .collect();
        // The angle and scale of a user-defined hatch are its lines' direction and spacing. One
        // family still has such a pair; two that are no longer square to each other may not.
        if let [(_, along, step)] = moved.as_slice()
            && library::is_user_pattern(&self.pattern)
        {
            let spacing = along.normalized().cross(*step).abs();
            if library::is_supported_hatch_pattern_scale(spacing) {
                self.angle = along.angle();
                self.scale = spacing;
            }
        }
        let to = library::effective_hatch_pattern_scale(self.scale);
        for (l, (base, along, step)) in self.pattern_lines.iter_mut().zip(moved) {
            let dir = along.angle();
            let base = base.rotate(-self.angle) / to;
            let step = step.rotate(-dir) / to;
            l.angle = (dir - self.angle).to_degrees();
            l.origin = (base.x, base.y);
            l.delta = (step.x, step.y);
            let stretch = along.len() * from / to;
            l.dashes.iter_mut().for_each(|dash| *dash *= stretch);
            l.file = None;
        }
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
