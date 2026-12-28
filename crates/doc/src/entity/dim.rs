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
        let mut transformed_x = if *x_type {
            m.apply_vec(x)
        } else {
            let y = m.apply_vec(x.perp());
            if m.is_mirroring() { y.perp() } else { -y.perp() }
        };
        // A zero block scale or edge-on projection can leave only trig roundoff.
        // Compare with the other axis well below SCALE XY's minimum ratio (1e-6 / 1e6).
        // Keep even shorter axes in nonsingular transforms from files.
        if m.det() == 0.0 {
            let fallback = if *x_type { -m.apply_vec(x.perp()).perp() } else { m.apply_vec(x) };
            if transformed_x.len() <= 1e-14 * fallback.len() {
                transformed_x = fallback;
            }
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
