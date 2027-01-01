use super::block::Insert;
use super::common::Handle;
use super::text::MText;
use super::{Deserialize, GSpline, Mat3, Serialize, Vec2, Vec3, one, standard, yes};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DimKind {
    /// Rotated linear dimension (horizontal = 0, vertical = 90°).
    Linear {
        rotation: f64,
    },
    Aligned,
    Angular,
    Angular3P,
    Diameter,
    Radius,
    /// The distance of `p13` from the datum `defpt` along the X axis (`x_type`) or the Y axis of
    /// the UCS it was placed in, whose X axis runs at `rotation` (radians) in the world.
    Ordinate {
        x_type: bool,
        #[serde(default)]
        rotation: f64,
    },
    ArcLength,
}

impl DimKind {
    /// Unequal scales can turn the two axes by different amounts. Transform the
    /// measured one, then recover the stored X direction, accounting for reflections.
    pub fn transform_ordinate_axis(&mut self, m: &Mat3) {
        let Self::Ordinate { x_type, rotation } = self else { return };
        let x = Vec2::from_angle(*rotation);
        let from_x = m.apply_vec(x);
        let y_perp = m.apply_vec(x.perp()).perp();
        // Scale-aware reflection check: ignore determinant roundoff when a collapsed
        // transform cancels a*d against b*c, while keeping genuine reflections at any scale.
        let scale = m.a.abs().max(m.b.abs()).max(m.c.abs()).max(m.d.abs());
        let mirrored = if scale > 0.0 {
            let (a, b, c, d) = (m.a / scale, m.b / scale, m.c / scale, m.d / scale);
            let (ad, bc) = (a * d, b * c);
            ad - bc < -8.0 * f64::EPSILON * (ad.abs() + bc.abs())
        } else {
            false
        };
        let from_y = if mirrored { y_perp } else { -y_perp };
        let (mut transformed_x, fallback) = if *x_type { (from_x, from_y) } else { (from_y, from_x) };
        // A nested zero scale or edge-on projection can leave roundoff in both
        // the measured axis and the determinant. Recover the turn from the other
        // axis well below SCALE XY's minimum ratio (1e-6 / 1e6).
        if transformed_x.len() <= 1e-14 * fallback.len() {
            transformed_x = fallback;
        }
        if transformed_x != Vec2::ZERO {
            *rotation = transformed_x.angle();
        }
    }
}

/// A dimension. Definition points follow DXF: `defpt` (10: dimension line point),
/// `p13`/`p14` (extension origins), `p15`/`p16` (arc/angle points), `text_mid` (11).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dimension {
    pub kind: DimKind,
    pub defpt: Vec3,
    pub text_mid: Vec3,
    #[serde(default)]
    pub p13: Vec3,
    #[serde(default)]
    pub p14: Vec3,
    #[serde(default)]
    pub p15: Vec3,
    #[serde(default)]
    pub p16: Vec3,
    /// "" = measured value, "<>" inside = measurement placeholder, " " = suppressed.
    #[serde(default)]
    pub text: String,
    #[serde(default = "standard")]
    pub style: String,
    /// The measurement as DXF group 42 has it: a length with DIMLFAC applied, an angle in radians
    /// ([`Self::with_factor`]).
    #[serde(default)]
    pub measurement: f64,
    #[serde(default)]
    pub text_rotation: f64,
    /// User moved the text (text_mid is authoritative).
    #[serde(default)]
    pub user_text_pos: bool,
    /// Anonymous block with the rendered geometry (from files); regenerated when edited.
    #[serde(default)]
    pub block: Option<String>,
    /// Insertion point (DXF group 12): a dimension moved by an older AutoCAD keeps its offset
    /// here with the `*D` block's contents left where they were, and is drawn translated by it.
    /// Zero once the geometry is regenerated from the definition points.
    #[serde(default)]
    pub insertion_point: Vec3,
    /// Per-dimension style overrides (DIMOVERRIDE): DimStyle field names (camelCase) → values,
    /// merged over the named style. May also hold [`Self::TEXT_INSIDE_BEFORE`], which is not a
    /// `DimStyle` field and is skipped when merging.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub overrides: serde_json::Map<String, serde_json::Value>,
    /// Associativity: which definition points follow which objects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assoc: Vec<DimAssoc>,
    /// Oblique extension lines, jogs, breaks and inspection frames.
    #[serde(default, skip_serializing_if = "DimMarks::is_empty")]
    pub marks: DimMarks,
}

impl Dimension {
    /// Key in [`Dimension::overrides`] where `DIMTEDIT` Left/Center/Right on a linear or aligned
    /// dimension saves the dimension's previous `textInside` (`DIMTIX`) override (`null` for none)
    /// so `Home` can restore it. Not a DXF dimension variable: saved in `CADCRAFT` xdata rather
    /// than `ACAD` `DSTYLE`.
    pub const TEXT_INSIDE_BEFORE: &str = "textInsideBeforeJust";

    /// The [`Self::measurement`] of this dimension, in paper space (`paper`) or model space, when
    /// its geometry measures `measured`: times the DIMLFAC of `style` and its own overrides. An
    /// angle takes no factor.
    pub fn with_factor(&self, measured: f64, style: &crate::DimStyle, paper: bool) -> f64 {
        match self.kind {
            DimKind::Angular | DimKind::Angular3P => measured,
            _ => measured * style.with_overrides(&self.overrides).linear_factor_in(paper),
        }
    }
}

/// What dimension edits add to a dimension's drawing: DIMEDIT Oblique, DIMJOGLINE, DIMJOGGED,
/// DIMBREAK and DIMINSPECT.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DimMarks {
    /// Angle (radians) of the extension lines of a linear or aligned dimension; None =
    /// perpendicular to the dimension line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oblique: Option<f64>,
    /// A jog on the dimension line of a linear or aligned dimension, at this point (DIMJOGLINE).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jog_line: Option<Vec3>,
    /// A jogged radius dimension (DIMJOGGED).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jogged: Option<JoggedRadius>,
    /// Gaps in the dimension and extension lines (DIMBREAK).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub breaks: Vec<DimBreak>,
    /// Inspection frame, label and rate (DIMINSPECT).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inspect: Option<Inspection>,
}

impl DimMarks {
    pub fn is_empty(&self) -> bool {
        *self == DimMarks::default()
    }

    /// Transform the points and angles (part of [`super::EntityKind::transform`]).
    pub(super) fn transform(&mut self, t3: &dyn Fn(&mut Vec3), rot: f64, s: f64, mirror: bool) {
        if let Some(a) = &mut self.oblique {
            // A mirror reflects a direction about the mirror line: `rot` is the transformed X
            // axis (twice the mirror line's angle), so a direction `a` lands at `rot - a`.
            *a = cadcraft_geom::norm_angle(if mirror { rot - *a } else { *a + rot });
        }
        if let Some(j) = &mut self.jog_line {
            t3(j);
        }
        if let Some(j) = &mut self.jogged {
            t3(&mut j.center);
            t3(&mut j.jog);
        }
        for b in &mut self.breaks {
            t3(&mut b.at);
            b.size *= s;
        }
    }
}

/// The definition of a jogged radius dimension: the dimension line starts at an overriding
/// centre and jogs on its way to the arc.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct JoggedRadius {
    /// Where the dimension line starts instead of the true centre.
    pub center: Vec3,
    /// The middle of the jog.
    pub jog: Vec3,
}

/// A gap in a dimension's lines: everything within `size / 2` of `at` is left out.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DimBreak {
    pub at: Vec3,
    pub size: f64,
    /// Made by DIMBREAK Auto (recomputed by the next Auto) rather than picked by hand.
    pub auto: bool,
}

/// An inspection dimension (DIMINSPECT).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Inspection {
    /// Frame shape: 0 round ends, 1 angular ends, 2 none.
    pub shape: u8,
    /// Text left of the value ("" = none).
    pub label: String,
    /// Inspection rate right of the value ("" = none).
    pub rate: String,
}

/// A dimension definition point that follows an object (associative dimensions).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DimAssoc {
    /// Definition point: "defpt", "p13", "p14", "p15" or "p16".
    pub point: String,
    /// The object it is attached to.
    pub handle: Handle,
    pub snap: AssocSnap,
}

/// Where on the object an associative definition point sits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AssocSnap {
    /// Start point of a line/arc (or polyline vertex 0).
    Start,
    /// End point of a line/arc.
    End,
    Mid,
    /// Centre of a circle/arc.
    Center,
    /// On a circle/arc at a fixed angle (radians) from its centre.
    OnCircle {
        angle: f64,
    },
    /// Intersection of this (line) object with another line.
    Intersection {
        other: Handle,
    },
    /// Vertex `index` of a polyline.
    Vertex {
        index: usize,
    },
    /// Centre of a polyline's arc segment, the one that starts at vertex `segment`.
    SegmentCenter {
        segment: usize,
    },
    /// On the circle of a polyline's arc segment at a fixed angle (radians) from its centre.
    OnSegment {
        segment: usize,
        angle: f64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Leader {
    pub vertices: Vec<Vec3>,
    #[serde(default = "yes")]
    pub arrow: bool,
    #[serde(default)]
    pub spline: bool,
    #[serde(default = "standard")]
    pub style: String,
    /// Per-leader style overrides (the `ACAD` DSTYLE xdata of a LEADER): DimStyle field names
    /// (camelCase) → values, merged over the named style as a dimension's are. A leader draws
    /// with its arrow size, overall scale, leader arrowhead and dimension line colour.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub overrides: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MLeader {
    pub leaders: Vec<Vec<Vec3>>,
    pub landing: Vec3,
    pub dogleg: f64,
    pub text: Option<MText>,
    #[serde(default = "standard")]
    pub style: String,
    #[serde(default = "one")]
    pub arrow_size: f64,
    /// Leader lines are smooth curves through their points (leader type Spline). An empty
    /// `leaders` is a multileader without a leader line (leader type None).
    #[serde(default)]
    pub spline: bool,
    /// Block content in place of the text: a block reference placed at the landing.
    #[serde(default)]
    pub block: Option<Insert>,
    /// Lines ruled under the text, from the side of the text that attaches to the landing
    /// (DXF attachment types 5, 6 and 8); `None`: no line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<MLeaderUnderline>,
}

/// Which lines of a multileader's text are underlined.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MLeaderUnderline {
    /// Attachment 5: bottom of the bottom line, bottom line underlined.
    BottomLine,
    /// Attachment 6: bottom of the top line, top line underlined.
    TopLine,
    /// Attachment 8: bottom of the top line, every line underlined.
    AllLines,
}

impl MLeader {
    /// Each leader line as drawn: through its points to the landing, smoothed for spline leaders.
    pub fn leader_paths(&self) -> Vec<Vec<Vec2>> {
        self.leaders
            .iter()
            .map(|l| {
                let pts: Vec<Vec2> = l.iter().map(|v| v.xy()).chain(std::iter::once(self.landing.xy())).collect();
                if self.spline && pts.len() > 2 { GSpline::from_fit_points(&pts).tessellate(1e-3) } else { pts }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapsed_ordinate_fallback_ignores_determinant_cancellation_roundoff() {
        // Rotate -> collapse X -> rotate back: mathematically det == 0, but float roundoff can
        // make det slightly negative at some angles. The fallback direction must stay consistent.
        for i in 1..200 {
            let theta = f64::from(i) * 0.015;
            let m = Mat3::rotate(theta).then_before(Mat3::scale(0.0, 1.0)).then_before(Mat3::rotate(-theta));
            let mut k = DimKind::Ordinate { x_type: true, rotation: theta };
            k.transform_ordinate_axis(&m);
            let DimKind::Ordinate { rotation, .. } = k else { panic!("expected Ordinate") };
            let got = Vec2::from_angle(rotation);
            let want = Vec2::from_angle(theta);
            assert!(got.dot(want) > 0.999999, "theta={theta}: flipped to {rotation} (det={})", m.det());
        }
        // Small valid mirrored scales must still keep their reflection.
        for (sx, sy) in [(1e-6, -1e-6), (1e-6, -1e6)] {
            let m = Mat3::scale(sx, sy);
            let mut k = DimKind::Ordinate { x_type: false, rotation: 0.0 };
            k.transform_ordinate_axis(&m);
            let DimKind::Ordinate { rotation, .. } = k else { panic!("expected Ordinate") };
            assert!((Vec2::from_angle(rotation) - Vec2::new(1.0, 0.0)).len() < 1e-9, "({sx},{sy}): {rotation}");
        }
    }
}
