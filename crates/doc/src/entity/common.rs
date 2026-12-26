use super::{Color, Deserialize, Serialize, Vec3};

/// A database handle (DXF group 5), unique per drawing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Handle(pub u64);

impl Handle {
    pub fn hex(self) -> String {
        format!("{:X}", self.0)
    }
    pub fn parse_hex(s: &str) -> Option<Handle> {
        let s = s.trim();
        if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u64::from_str_radix(s, 16).ok().map(Handle)
    }
}

/// Lineweight in hundredths of a millimetre, or a logical value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Lineweight {
    #[default]
    ByLayer,
    ByBlock,
    Default,
    /// 0..=211 (hundredths of mm).
    Mm100(u16),
}

impl Lineweight {
    /// The standard lineweight values (mm × 100).
    pub const STANDARD: [u16; 24] = [0, 5, 9, 13, 15, 18, 20, 25, 30, 35, 40, 50, 53, 60, 70, 80, 90, 100, 106, 120, 140, 158, 200, 211];
    pub fn to_dxf(self) -> i16 {
        match self {
            Lineweight::ByLayer => -1,
            Lineweight::ByBlock => -2,
            Lineweight::Default => -3,
            Lineweight::Mm100(v) => v.min(211) as i16,
        }
    }
    pub fn from_dxf(v: i16) -> Lineweight {
        match v {
            -2 => Lineweight::ByBlock,
            -3 => Lineweight::Default,
            0..=211 => Lineweight::Mm100(v as u16),
            _ => Lineweight::ByLayer,
        }
    }
    pub fn name(self) -> String {
        match self {
            Lineweight::ByLayer => "ByLayer".into(),
            Lineweight::ByBlock => "ByBlock".into(),
            Lineweight::Default => "Default".into(),
            Lineweight::Mm100(v) => format!("{:.2} mm", f64::from(v) / 100.0),
        }
    }
}

/// Transparency: ByLayer, ByBlock, or 0..=90 percent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Transparency {
    #[default]
    ByLayer,
    ByBlock,
    Percent(u8),
}

impl Transparency {
    /// "ByLayer", "ByBlock" or the percentage ("50").
    pub fn name(&self) -> String {
        match self {
            Transparency::ByLayer => "ByLayer".into(),
            Transparency::ByBlock => "ByBlock".into(),
            Transparency::Percent(p) => p.to_string(),
        }
    }
}

/// The end ARC drew to, kept with the entity through copies and undo. The stored
/// geometry is always counterclockwise, so a clockwise arc ended at its start.
#[derive(Clone, Copy, Debug, Default)]
pub struct ArcContinuation {
    pub clockwise: bool,
}

/// Like the handle floor, drawing history does not change equality of file contents.
impl PartialEq for ArcContinuation {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// Properties every entity has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Common {
    pub layer: String,
    pub color: Color,
    pub linetype: String,
    pub lineweight: Lineweight,
    pub ltscale: f64,
    pub transparency: Transparency,
    pub visible: bool,
    /// Used only for ARC. Never written to a drawing or included in entity JSON.
    #[serde(skip)]
    pub arc_continuation: ArcContinuation,
    pub thickness: f64,
    pub extrusion: Vec3,
    /// Named plot style: `ByLayer`, `ByBlock` or a style of the layout's named (`.stb`) plot
    /// style table.
    pub plot_style: String,
    /// The annotation scales an annotative object supports (empty: not annotative).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub anno_scales: Vec<crate::AnnoScale>,
    /// Where an annotative object sits apart from its shared position at some of its scales
    /// (moved with its grips at that scale; ANNORESET clears them).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anno_moves: Vec<crate::AnnoMove>,
    /// Other applications' extended data (xdata) as read from the drawing file: whole
    /// applications, each from its `1001` group on. It is part of the object, so a copy of the
    /// object (COPY, MIRROR, ARRAY, paste) carries it, as in AutoCAD.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub xdata: Vec<RawTag>,
}

impl Default for Common {
    fn default() -> Self {
        Common {
            layer: "0".into(),
            color: Color::ByLayer,
            linetype: "ByLayer".into(),
            lineweight: Lineweight::ByLayer,
            ltscale: 1.0,
            transparency: Transparency::ByLayer,
            visible: true,
            arc_continuation: ArcContinuation::default(),
            thickness: 0.0,
            extrusion: Vec3::Z,
            plot_style: "ByLayer".into(),
            anno_scales: Vec::new(),
            anno_moves: Vec::new(),
            xdata: Vec::new(),
        }
    }
}

/// A raw DXF group: kept for round-tripping entities we do not model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RawTag {
    pub code: i32,
    pub value: String,
}

/// Registered application (DXF group 1001) of the raster image position lock: one application
/// group of an IMAGE entity, holding one group 1000 with [`IMAGE_LOCK_PAYLOAD`]. It belongs to the
/// entity, so a copy of the image carries it, and the entity in a block definition carries it to
/// every reference of that block. A missing group means the image is not locked. A group this
/// module did not write (a duplicate, an unknown payload, extra groups) does not lock the image
/// either: only the one canonical form does.
///
/// The lock lives in `Common::xdata` rather than in an `Image` field so it is the entity's own
/// data in every container, with no second store to keep in step.
pub const IMAGE_LOCK_APP: &str = "CADCRAFT_IMAGE_LOCK";
/// The group 1000 text of a locked image (version 1).
pub const IMAGE_LOCK_PAYLOAD: &str = "v1:locked";

/// Whether a run of an entity's xdata holds the raster image position lock ([`IMAGE_LOCK_APP`]),
/// with the strict rule of [`Common::image_position_locked`].
///
/// One predicate serves the entity and every writer that is about to replace the run, so a raw
/// xdata write can be told not to change whether a picture is locked.
pub fn xdata_locks_position(xdata: &[RawTag]) -> bool {
    let mut found = false;
    let mut i = 0;
    while let Some(t) = xdata.get(i) {
        if t.code == 1001 && t.value.eq_ignore_ascii_case(IMAGE_LOCK_APP) {
            // A second payload means this is not the one group we wrote.
            if found {
                return false;
            }
            let end = xdata.get(i + 1..).and_then(|r| r.iter().position(|x| x.code == 1001)).map_or(xdata.len(), |n| i + 1 + n);
            let chunk = xdata.get(i + 1..end).unwrap_or(&[]);
            let [only] = chunk else { return false };
            if only.code != 1000 || only.value != IMAGE_LOCK_PAYLOAD {
                return false;
            }
            found = true;
            i = end;
            continue;
        }
        i += 1;
    }
    found
}

impl Common {
    /// Whether "Match orientation to layout" is on for this annotative object (AutoCAD's
    /// `AcadAnnoPO` xdata = 1). AutoCAD draws such text upright and ignores its stored rotation.
    /// The object's own `AcadAnnotative` xdata never reaches [`Common::xdata`] (the reader drops
    /// it), so the `AcadAnnoPO` flag alone decides.
    pub fn matches_layout_orientation(&self) -> bool {
        let app = self.xdata.iter().position(|t| t.code == 1001 && t.value.trim().eq_ignore_ascii_case("AcadAnnoPO"));
        let Some(at) = app else { return false };
        self.xdata
            .iter()
            .skip(at + 1)
            .take_while(|t| t.code != 1001)
            .find(|t| t.code == 1070)
            .is_some_and(|t| t.value.trim().parse::<i64>().is_ok_and(|v| v != 0))
    }

    /// The position of this raster image is locked ([`IMAGE_LOCK_APP`]). Strict: exactly one
    /// application group, with exactly the canonical group 1000 (the text is not trimmed or
    /// case-folded). Anything else — no group, two of them, another payload, extra groups — does
    /// not lock it, so a malformed or unknown payload read from a file can never pin an image.
    pub fn image_position_locked(&self) -> bool {
        xdata_locks_position(&self.xdata)
    }

    /// Lock or unlock the position of this raster image. Locking replaces every
    /// [`IMAGE_LOCK_APP`] group with the one canonical payload; unlocking removes only those
    /// groups, leaving every other application's data as it was.
    pub fn set_image_position_locked(&mut self, locked: bool) {
        let mut out = Vec::with_capacity(self.xdata.len() + 2);
        let mut i = 0;
        while let Some(t) = self.xdata.get(i) {
            if t.code == 1001 && t.value.eq_ignore_ascii_case(IMAGE_LOCK_APP) {
                i = self.xdata.get(i + 1..).and_then(|r| r.iter().position(|x| x.code == 1001)).map_or(self.xdata.len(), |n| i + 1 + n);
                continue;
            }
            out.push(t.clone());
            i += 1;
        }
        if locked {
            out.push(RawTag { code: 1001, value: IMAGE_LOCK_APP.into() });
            out.push(RawTag { code: 1000, value: IMAGE_LOCK_PAYLOAD.into() });
        }
        self.xdata = out;
    }
}
