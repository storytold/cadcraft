//! DXF data shared by the reader and the writer beyond plain entity geometry:
//! dimension-variable group codes (DIMSTYLE records and the `ACAD` "DSTYLE" override xdata,
//! both per the DXF Reference), arrowhead block names, extended-data helpers and the
//! CADCraft-owned payloads (exact associativity, table flags, hatch gradients, parametric
//! constraints).
//!
//! CADCraft's own data lives under the registered application `CADCRAFT` (xdata) and the
//! named-object-dictionary entries `CADCRAFT_CONSTRAINTS`, `CADCRAFT_LAYERSTATES`,
//! `CADCRAFT_PLOTSTYLES` (and `_2`… after it), `CADCRAFT_HANDSEED` and `CADCRAFT_MLEADERSTYLE` (XRECORDs). Other
//! readers keep or ignore them.

use std::collections::HashMap;

use cadcraft_color::{Color, Rgb, nearest_aci};
use cadcraft_doc::{ArrayParams, AssocSnap, Constraint, DimAssoc, DimStyle, Handle, LayerState, Parametric, PlotStyleTable};
use cadcraft_render::Arrowhead;
use craft_dxf::{Tag, Version};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Registered application name of CADCraft's extended data.
pub(crate) const APP: &str = "CADCRAFT";
/// Named-object-dictionary key of the constraint XRECORD.
pub(crate) const CONSTRAINTS_KEY: &str = "CADCRAFT_CONSTRAINTS";
/// Named-object-dictionary key of the saved layer states XRECORD.
pub(crate) const LAYER_STATES_KEY: &str = "CADCRAFT_LAYERSTATES";
/// Named-object-dictionary key of the drawing's plot style tables XRECORD.
pub(crate) const PLOT_STYLES_KEY: &str = "CADCRAFT_PLOTSTYLES";
/// Named-object-dictionary key of the annotative scaling XRECORD.
pub(crate) const ANNOTATION_KEY: &str = "CADCRAFT_ANNOTATION";
/// Named-object-dictionary key of the plot style names dictionary (DXF Reference): its entries
/// name `ACDBPLACEHOLDER` objects, and layers and objects point at them with group 390.
pub(crate) const PLOT_STYLE_NAMES_KEY: &str = "ACAD_PLOTSTYLENAME";
/// Named-object-dictionary key of the named page setups dictionary: its entries name
/// PLOTSETTINGS objects (Autodesk DXF Reference, PLOTSETTINGS).
pub(crate) const PLOT_SETTINGS_KEY: &str = "ACAD_PLOTSETTINGS";
/// Named-object-dictionary key of the XRECORD holding the drawing's next entity handle (hex).
pub(crate) const HANDSEED_KEY: &str = "CADCRAFT_HANDSEED";
/// Named-object-dictionary key of the XRECORD holding the current multileader style.
pub(crate) const MLEADER_STYLE_KEY: &str = "CADCRAFT_MLEADERSTYLE";
/// Named-object-dictionary key of the XRECORD holding model space's current UCS name ($UCSNAME,
/// which the DWG bridge drops).
pub(crate) const UCS_NAME_KEY: &str = "CADCRAFT_UCSNAME";
/// Named-object-dictionary key of the XRECORD an autosave has when its visual styles in the older
/// layout came from a file before 2013 ([`cadcraft_doc::foreign::Foreign::older_styles`]), or, with
/// the text [`OLDER_STYLES_LISTED`], when only those its 340 groups name did.
pub(crate) const OLDER_STYLES_KEY: &str = "CADCRAFT_OLDERSTYLES";
pub(crate) const OLDER_STYLES_LISTED: &str = "LISTED";
/// Header-value key of the `*Active` VPORT records' group 72 ("Circle sides" in the DXF
/// Reference, VPORT), kept as the file has it so that a save writes it back. CADCraft gives it no
/// meaning of its own, and a drawing that stores none is written without it.
pub(crate) const VPORT_CIRCLE_SIDES_KEY: &str = "CADCRAFT_VPORT_CIRCLE_SIDES";

/// `v` when a VPORT group 72 can hold it: a 16-bit integer, the type of groups 60-79 (DXF
/// Reference, Group Code Value Types).
pub(crate) fn circle_sides(v: i64) -> Option<i64> {
    i16::try_from(v).ok().map(i64::from)
}

/// Whether the UCS at `origin` with axes `x`, `y` is exactly the named UCS `u` (to rounding):
/// only then is the current UCS still that named one, read or written. The origin may differ by
/// printing round-off only: we write the shortest exact form and other programs 15–16
/// significant digits (half a unit in the 15th is 5e-16 of the value), so 1e-14 of the value,
/// plus 1e-9 near the World origin, covers it while even 1e12 away a 0.5 move is a different UCS.
/// The axes match to 1e-9 of their length, so short axes turned to another direction don't.
pub(crate) fn is_named_frame(u: &cadcraft_doc::Ucs, origin: cadcraft_geom::Vec3, x: cadcraft_geom::Vec3, y: cadcraft_geom::Vec3) -> bool {
    let axis = |a: cadcraft_geom::Vec3, b: cadcraft_geom::Vec3| (a - b).len() <= 1e-9 * a.len().max(b.len());
    (origin - u.origin).len() <= 1e-9 + 1e-14 * origin.len() && axis(x, u.x_axis) && axis(y, u.y_axis)
}

/// The UCS table record named `name` whose frame the UCS at `origin`, `x`, `y` still is: the only
/// case in which a current UCS (model space's or a layout's, read or written) keeps that name.
pub(crate) fn named_ucs<'a>(
    ucss: &'a [cadcraft_doc::Ucs],
    name: &str,
    origin: cadcraft_geom::Vec3,
    x: cadcraft_geom::Vec3,
    y: cadcraft_geom::Vec3,
) -> Option<&'a cadcraft_doc::Ucs> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    ucss.iter().find(|u| u.name.eq_ignore_ascii_case(name) && is_named_frame(u, origin, x, y))
}

/// The drawing's UCSs by name with its ASCII letters lower-cased, each name with its positions in
/// table order, so the named UCS of each of many layouts is found without scanning every UCS: a
/// file of N layouts each naming one of N UCSs cost N² name comparisons (#1924).
pub(crate) struct UcsNames<'a> {
    ucss: &'a [cadcraft_doc::Ucs],
    at: std::collections::BTreeMap<String, Vec<usize>>,
}

impl<'a> UcsNames<'a> {
    pub(crate) fn new(ucss: &'a [cadcraft_doc::Ucs]) -> Self {
        let mut at: std::collections::BTreeMap<String, Vec<usize>> = std::collections::BTreeMap::new();
        for (i, u) in ucss.iter().enumerate() {
            at.entry(u.name.to_ascii_lowercase()).or_default().push(i);
        }
        UcsNames { ucss, at }
    }

    /// What [`named_ucs`] finds: the first UCS named `name` (without case) whose frame is
    /// `origin`, `x`, `y`.
    pub(crate) fn named(
        &self,
        name: &str,
        origin: cadcraft_geom::Vec3,
        x: cadcraft_geom::Vec3,
        y: cadcraft_geom::Vec3,
    ) -> Option<&'a cadcraft_doc::Ucs> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let ucss = self.ucss;
        self.at.get(&name.to_ascii_lowercase())?.iter().filter_map(|&i| ucss.get(i)).find(|u| is_named_frame(u, origin, x, y))
    }
}

/// The entries of a list (a table's records, a drawing's styles), by name with its ASCII letters
/// lower-cased, each name at the position of its first entry. A later record of a name replaces
/// the first, which keeps its place and takes the later record's name. Each record or lookup is
/// then a map lookup, not a scan of the list: a file of N records, or of N objects each naming one
/// of N styles, cost N² name comparisons (#1924). Ordered by name rather than hashed, so its cost
/// does not depend on hash keys.
#[derive(Default)]
pub(crate) struct ByName(std::collections::BTreeMap<String, usize>);

impl ByName {
    /// The entries the list starts with; the first of a name is the one kept.
    pub(crate) fn new<T>(list: &[T], name: impl Fn(&T) -> &str) -> Self {
        ByName(list.iter().enumerate().rev().map(|(i, t)| (name(t).to_ascii_lowercase(), i)).collect())
    }

    /// Put `item`, named `name`, in place of the first entry of that name, else at the end.
    pub(crate) fn put<T>(&mut self, list: &mut Vec<T>, name: &str, item: T) {
        let key = name.to_ascii_lowercase();
        match self.0.get(&key).and_then(|&i| list.get_mut(i)) {
            Some(x) => *x = item,
            None => {
                self.0.insert(key, list.len());
                list.push(item);
            }
        }
    }

    /// The position of the first entry named `name` (ignoring ASCII case), while the list has
    /// changed only through [`ByName::put`] since [`ByName::new`].
    pub(crate) fn position(&self, name: &str) -> Option<usize> {
        self.0.get(&name.to_ascii_lowercase()).copied()
    }
}

/// Whether `x` and `y` can be a UCS's axes: finite, not zero and not along each other (relative
/// to their lengths, so short but square axes are fine). Read and written by the same rule.
pub(crate) fn usable_axes(x: cadcraft_geom::Vec3, y: cadcraft_geom::Vec3) -> bool {
    x.is_finite() && y.is_finite() && x.len() > 1e-12 && y.len() > 1e-12 && x.cross(y).len() > 1e-9 * x.len() * y.len()
}
/// Most plot style tables and plot style names read from a file.
pub(crate) const MAX_PLOT_STYLE_TABLES: usize = 1000;
pub(crate) const MAX_PLOT_STYLE_NAMES: usize = 100_000;

/// Caps for hostile input.
pub(crate) const MAX_XDATA_ITEMS: usize = 4096;
pub(crate) const MAX_PAYLOAD: usize = 64 << 20;
pub(crate) const MAX_CONSTRAINTS: usize = 1_000_000;
pub(crate) const MAX_LAYER_STATES: usize = 100_000;

/// How a dimension variable is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum K {
    Real,
    Int,
    Bool,
    Str,
    /// ACI colour number (0 ByBlock, 256 ByLayer).
    Color,
    /// A character stored as its code (DIMDSEP).
    Char,
    /// Handle of a STYLE record (DIMTXSTY).
    TextStyle,
    /// Handle of an arrowhead BLOCK_RECORD (DIMBLK, DIMBLK1, DIMBLK2, DIMLDRBLK).
    Block,
    /// Handle of an LTYPE record (DIMLTYPE, DIMLTEX1, DIMLTEX2); "" (ByBlock) isn't written.
    Linetype,
    /// The jog angle (DIMJOGANG): degrees in the style and in DIMSTYLE groups, radians in xdata and
    /// the header. Groups and xdata are read in either unit ([`jog_degrees`]). A non-default angle
    /// is written both as a group and as xdata from R2004 on.
    Angle,
}

/// [`DimStyle`] field (camelCase) → DIMSTYLE group code (DXF Reference, DIMSTYLE table). The
/// same codes identify variables in the DSTYLE override xdata.
pub(crate) const DIM_CODES: &[(&str, i32, K)] = &[
    ("post", 3, K::Str),
    ("altPost", 4, K::Str),
    ("scale", 40, K::Real),
    ("arrowSize", 41, K::Real),
    ("extOffset", 42, K::Real),
    ("baselineSpacing", 43, K::Real),
    ("extExtend", 44, K::Real),
    ("round", 45, K::Real),
    ("dimLineExtend", 46, K::Real),
    ("tolPlus", 47, K::Real),
    ("tolMinus", 48, K::Real),
    ("textHeight", 140, K::Real),
    ("centerMark", 141, K::Real),
    ("tickSize", 142, K::Real),
    ("altFactor", 143, K::Real),
    ("linearFactor", 144, K::Real),
    ("tolScale", 146, K::Real),
    ("textGap", 147, K::Real),
    ("altRound", 148, K::Real),
    ("tolerance", 71, K::Bool),
    ("limits", 72, K::Bool),
    ("textInsideHorizontal", 73, K::Bool),
    ("textOutsideHorizontal", 74, K::Bool),
    ("suppressExt1", 75, K::Bool),
    ("suppressExt2", 76, K::Bool),
    ("textAbove", 77, K::Int),
    ("zeroSuppression", 78, K::Int),
    ("alt", 170, K::Bool),
    ("altDecimals", 171, K::Int),
    ("dimLineColor", 176, K::Color),
    ("extLineColor", 177, K::Color),
    ("textColor", 178, K::Color),
    ("angularDecimals", 179, K::Int),
    ("decimals", 271, K::Int),
    ("tolDecimals", 272, K::Int),
    ("altUnit", 273, K::Int),
    ("angularUnit", 275, K::Int),
    ("fractionFormat", 276, K::Int),
    ("linearUnit", 277, K::Int),
    ("decimalSeparator", 278, K::Char),
    ("textJust", 280, K::Int),
    ("tolZeroSuppression", 284, K::Int),
    ("altZeroSuppression", 285, K::Int),
    ("altTolZeroTight", 286, K::Int),
    ("userPositionedText", 288, K::Bool),
    ("textStyle", 340, K::TextStyle),
    ("arrowBlock", 342, K::Block),
    ("arrowBlock1", 343, K::Block),
    ("arrowBlock2", 344, K::Block),
    ("fixedExtLength", 49, K::Real),
    ("jogAngle", 50, K::Angle),
    // DIMTFILL and DIMTFILLCLR (Open Design Specification for .dwg files 5.4.1, DIMSTYLE). In a
    // DIMSTYLE record 70 also holds the record's flags, which come first.
    ("textFill", 69, K::Int),
    ("textFillColor", 70, K::Color),
    ("angularZeroSuppression", 79, K::Int),
    ("arcSymbol", 90, K::Int),
    ("textVerticalPos", 145, K::Real),
    ("forceLineInside", 172, K::Bool),
    ("textInside", 174, K::Bool),
    ("suppressOutsideArrows", 175, K::Bool),
    ("textMove", 279, K::Int),
    ("suppressDim1", 281, K::Bool),
    ("suppressDim2", 282, K::Bool),
    ("tolJust", 283, K::Int),
    ("fit", 289, K::Int),
    ("fixedExt", 290, K::Bool),
    ("leaderArrowBlock", 341, K::Block),
    ("dimLinetype", 345, K::Linetype),
    ("extLinetype1", 346, K::Linetype),
    ("extLinetype2", 347, K::Linetype),
    ("dimLineweight", 371, K::Int),
    ("extLineweight", 372, K::Int),
];

/// DIMSAH: separate arrow blocks in use.
pub(crate) const DIMSAH: i32 = 173;
/// DIMPOST's group in DIMSTYLE records.
pub(crate) const DIMPOST: i32 = 3;

/// Variables newer than R2000: DIMFXL, DIMJOGANG, DIMTFILL, DIMTFILLCLR, DIMARCSYM, DIMFXLON,
/// DIMLTYPE, DIMLTEX1, DIMLTEX2. Files of a variable's [`newer_since`] version or later get it as
/// a DIMSTYLE group (R2004, and R2007 for DIMTFILL and DIMTFILLCLR); older files get it in a
/// style's `CADCRAFT` "DIMVARS" xdata (`1070 <code>` then the value, like DSTYLE) instead of a
/// group an older reader doesn't expect. The reader takes both, the xdata over the group, except
/// for DIMJOGANG, where a usable group comes before the xdata. A non-default DIMJOGANG goes in
/// the xdata (in radians) as well in files that have the group, for CADCraft versions that read
/// the group as radians and let the xdata override it (#4757).
pub(crate) const NEWER_CODES: &[i32] = &[49, 50, 69, 70, 90, 290, 345, 346, 347];
/// The first version with [`NEWER_CODES`] as DIMSTYLE groups, except DIMTFILL and DIMTFILLCLR
/// (see [`newer_since`]): the others came with AutoCAD 2006, whose files are the 2004 format
/// (AC1018).
pub(crate) const NEWER_SINCE: Version = Version::R2004;

/// The first version that has `code` (one of [`NEWER_CODES`]) as a DIMSTYLE group: R2007 for
/// DIMTFILL and DIMTFILLCLR (Open Design Specification for .dwg files 5.4.1), else
/// [`NEWER_SINCE`].
pub(crate) fn newer_since(code: i32) -> Version {
    if matches!(code, 69 | 70) { Version::R2007 } else { NEWER_SINCE }
}
/// Xdata list name of [`NEWER_CODES`] values.
pub(crate) const DIMVARS_LIST: &str = "DIMVARS";

pub(crate) fn dim_code(field: &str) -> Option<(i32, K)> {
    DIM_CODES.iter().find(|(f, _, _)| *f == field).map(|(_, c, k)| (*c, *k))
}
pub(crate) fn dim_field(code: i32) -> Option<(&'static str, K)> {
    DIM_CODES.iter().find(|(_, c, _)| *c == code).map(|(f, _, k)| (*f, *k))
}

/// The canonical JSON of a dimension-variable value (as a serialised [`DimStyle`] holds it),
/// or `None` when the value is unusable for the field.
///
/// Working it out serialises a whole style twice, and a drawing's dimensions override the same few
/// values over and over (thousands of dimensions on a structural plan), so answers are kept per
/// thread, by field and value: the answer depends on nothing else.
pub(crate) fn canonical(field: &str, v: &Value) -> Option<Value> {
    /// Answers kept before the memo starts over.
    const KEEP: usize = 4096;
    thread_local! {
        static MEMO: std::cell::RefCell<HashMap<(&'static str, String), Option<Value>>> = std::cell::RefCell::new(HashMap::new());
    }
    let field = DimStyle::field_name(field)?;
    // A finite number for a real field is taken as it is, unless out of range: what
    // `apply_fields` makes of it, without the round trip. These values differ from dimension to
    // dimension (DIMFXL), so they would only fill the memo.
    if let Some(x) = v.as_f64().filter(|x| x.is_finite())
        && real_field(field)
    {
        let n = serde_json::json!(x);
        return (!DimStyle::out_of_range(field, &n)).then_some(n);
    }
    let key = (field, v.to_string());
    if let Some(known) = MEMO.with_borrow(|m| m.get(&key).cloned()) {
        return known;
    }
    let answer = canonical_uncached(field, v);
    MEMO.with_borrow_mut(|m| {
        if m.len() >= KEEP {
            m.clear();
        }
        m.insert(key, answer.clone());
    });
    answer
}

/// Whether the [`DimStyle`] field `field` holds a real number (it serialises as a float).
fn real_field(field: &str) -> bool {
    static DEFAULTS: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let defaults = DEFAULTS.get_or_init(|| serde_json::to_value(DimStyle::default()).unwrap_or_default());
    defaults.get(field).is_some_and(Value::is_f64)
}

/// [`canonical`] for the field `field` (a [`DimStyle::field_name`]), worked out.
fn canonical_uncached(field: &'static str, v: &Value) -> Option<Value> {
    let mut st = DimStyle::default();
    let mut m = serde_json::Map::new();
    m.insert(field.to_string(), v.clone());
    if !st.apply_fields(&m).is_empty() {
        return None;
    }
    serde_json::to_value(&st).ok()?.get(field).cloned()
}

/// A dimension variable encoded for a group: real, angle, integer, string or handle.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DimVal {
    Real(f64),
    /// Degrees, as a DIMSTYLE group holds it; xdata and the header hold radians.
    Angle(f64),
    Int(i64),
    Str(String),
    Handle(String),
}

/// Name → handle lookups of the writer: text styles, arrowhead blocks and linetypes.
pub(crate) type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Encode a canonical field value. `style` / `block` / `ltype` map names to handles.
pub(crate) fn encode(kind: K, v: &Value, style: Lookup, block: Lookup, ltype: Lookup) -> Option<DimVal> {
    Some(match kind {
        K::Real => DimVal::Real(v.as_f64().filter(|x| x.is_finite())?),
        K::Int => DimVal::Int(v.as_i64()?),
        K::Bool => DimVal::Int(i64::from(v.as_bool()?)),
        K::Str => DimVal::Str(v.as_str()?.to_string()),
        K::Color => DimVal::Int(i64::from(serde_json::from_value::<Color>(v.clone()).ok()?.to_aci())),
        K::Char => DimVal::Int(i64::from(u32::from(v.as_str()?.chars().next().unwrap_or('.')))),
        K::TextStyle => DimVal::Handle(style(v.as_str()?)?),
        K::Block => {
            let name = v.as_str()?;
            DimVal::Handle(if name.trim().is_empty() { "0".to_string() } else { block(name)? })
        }
        K::Linetype => DimVal::Handle(ltype(v.as_str().filter(|n| !n.trim().is_empty())?)?),
        K::Angle => DimVal::Angle(v.as_f64().filter(|x| x.is_finite())?),
    })
}

/// A jog angle from a DIMSTYLE group or xdata, in degrees, or `None` when a style can't take it.
/// A group holds degrees, but CADCraft used to write radians there (#4757), and xdata holds
/// radians. The angles a style takes, 5 to 90 degrees, are 0.087 to 1.571 in radians, so the value
/// tells the unit.
fn jog_degrees(x: f64) -> Option<f64> {
    // Rounded so that whole degrees come back whole.
    [x, x.to_degrees()].into_iter().map(|deg| (deg * 1e9).round() / 1e9).find(|deg| (5.0..=90.0).contains(deg))
}

/// Decode a group value into the JSON a [`DimStyle`] field takes. `styles` / `blocks` /
/// `ltypes` map upper-case handles to names.
pub(crate) fn decode(
    kind: K,
    t: &Tag,
    styles: &HashMap<String, String>,
    blocks: &HashMap<String, String>,
    ltypes: &HashMap<String, String>,
) -> Option<Value> {
    Some(match kind {
        K::Real => {
            let x = t.f64();
            if !x.is_finite() {
                return None;
            }
            serde_json::json!(x)
        }
        K::Int => serde_json::json!(t.i64()),
        K::Bool => Value::Bool(t.i64() != 0),
        K::Str => Value::String(t.str()),
        K::Color => serde_json::to_value(Color::from_aci(i16::try_from(t.i64()).ok()?)).ok()?,
        K::Char => Value::String(char::from_u32(u32::try_from(t.i64()).ok()?).filter(|c| !c.is_control())?.to_string()),
        K::TextStyle => Value::String(styles.get(&t.str().trim().to_ascii_uppercase())?.clone()),
        K::Block => {
            let h = t.str().trim().to_ascii_uppercase();
            if h.is_empty() || h == "0" { Value::String(String::new()) } else { Value::String(blocks.get(&h)?.clone()) }
        }
        K::Linetype => {
            let h = t.str().trim().to_ascii_uppercase();
            if h.is_empty() || h == "0" { Value::String(String::new()) } else { Value::String(ltypes.get(&h)?.clone()) }
        }
        K::Angle => serde_json::json!(jog_degrees(t.f64())?),
    })
}

/// Block names of the arrowheads (the DIMBLK names of the DXF Reference); geometry is ours.
pub(crate) const ARROWS: &[(Arrowhead, &str)] = &[
    (Arrowhead::ClosedFilled, "_ClosedFilled"),
    (Arrowhead::ClosedBlank, "_ClosedBlank"),
    (Arrowhead::Closed, "_Closed"),
    (Arrowhead::Dot, "_Dot"),
    (Arrowhead::DotSmall, "_DotSmall"),
    (Arrowhead::DotBlank, "_DotBlank"),
    (Arrowhead::Oblique, "_Oblique"),
    (Arrowhead::ArchTick, "_ArchTick"),
    (Arrowhead::Open, "_Open"),
    (Arrowhead::Open90, "_Open90"),
    (Arrowhead::Open30, "_Open30"),
    (Arrowhead::Origin, "_Origin"),
    (Arrowhead::Origin2, "_Origin2"),
    (Arrowhead::Small, "_Small"),
    (Arrowhead::BoxFilled, "_BoxFilled"),
    (Arrowhead::BoxBlank, "_BoxBlank"),
    (Arrowhead::DatumFilled, "_DatumFilled"),
    (Arrowhead::DatumBlank, "_DatumBlank"),
    (Arrowhead::Integral, "_Integral"),
    (Arrowhead::None, "_None"),
];

/// True for a standard arrowhead block name (case-insensitive).
pub(crate) fn is_standard_arrow(name: &str) -> bool {
    ARROWS.iter().any(|(_, n)| n.eq_ignore_ascii_case(name))
}

/// The block an arrow name is written as when no user block has that name: names starting
/// with `_` are kept (block names are case-insensitive), other recognised names become the
/// standard name; unrecognised names (which draw as closed filled) give `None`.
pub(crate) fn arrow_block_name(name: &str) -> Option<(String, Arrowhead)> {
    let n = name.trim();
    if n.is_empty() {
        return None;
    }
    let kind = Arrowhead::parse(n);
    let norm: String = n.trim_start_matches('_').chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
    if kind == Arrowhead::ClosedFilled && !matches!(norm.as_str(), "closedfilled" | "filled") {
        return None;
    }
    let std_name = ARROWS.iter().find(|(k, _)| *k == kind).map(|(_, s)| s.to_string())?;
    let keep = n.starts_with('_') && n.chars().skip(1).all(|c| c.is_ascii_alphanumeric());
    Some((if keep { n.to_string() } else { std_name }, kind))
}

/// Applications whose xdata carries layer properties: transparency and description.
pub(crate) const LAYER_TRANSPARENCY_APP: &str = "AcCmTransparency";
pub(crate) const LAYER_DESCRIPTION_APP: &str = "AcAecLayerStandard";

/// A transparency percentage (0..=90) as an `AcCmTransparency` value: the alpha with the
/// "by alpha" flag (0x02 in the top byte).
pub(crate) fn transparency_to_dxf(percent: u8) -> i64 {
    let t = u32::from(percent.min(90));
    i64::from(0x0200_0000 | ((100 - t) * 255 / 100))
}

/// The percentage of an `AcCmTransparency` value; `None` unless it is "by alpha".
pub(crate) fn transparency_from_dxf(v: i64) -> Option<u8> {
    if (v >> 24) & 0xff != 2 {
        return None;
    }
    let alpha = u32::try_from(v & 0xff).ok()?;
    let opaque = (alpha * 100 + 127) / 255;
    u8::try_from(100u32.saturating_sub(opaque).min(90)).ok()
}

/// An xdata string cut to the 255 bytes a `1000` group may hold, at a character boundary.
pub(crate) fn xdata_str(s: &str) -> &str {
    let mut end = s.len().min(255);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or_default()
}

/// The extended data of one application: the groups after its `1001` up to the next `1001`.
pub(crate) fn xdata<'a>(tags: &'a [Tag], app: &str) -> &'a [Tag] {
    let Some(start) = tags.iter().position(|t| t.code == 1001 && t.str().trim().eq_ignore_ascii_case(app)) else { return &[] };
    let rest = tags.get(start + 1..).unwrap_or(&[]);
    let end = rest.iter().position(|t| t.code == 1001).unwrap_or(rest.len());
    rest.get(..end).unwrap_or(&[])
}

/// Whether xdata group `t` is the string `name` (any case): what names a list when a `1002 {`
/// follows it.
fn is_list_name(t: &Tag, name: &str) -> bool {
    t.code == 1000 && t.str().trim().eq_ignore_ascii_case(name)
}

/// Whether xdata group `t` is the control string `brace` (`{` or `}`).
fn is_brace(t: &Tag, brace: &str) -> bool {
    t.code == 1002 && t.str().trim() == brace
}

/// How many groups the body of a list takes at the start of `body` (the groups after its
/// `1002 {`), and whether a `1002 }` closes it there; a list left open runs to the end of the
/// run. Nested braces belong to the body.
fn xdata_list_body(body: &[Tag]) -> (usize, bool) {
    let mut depth = 0usize;
    for (i, t) in body.iter().enumerate() {
        if is_brace(t, "{") {
            depth += 1;
        } else if is_brace(t, "}") {
            if depth == 0 {
                return (i, true);
            }
            depth -= 1;
        }
    }
    (body.len(), false)
}

/// The body of the first list `1000 <name>` `1002 {` … `1002 }` of an xdata run and whether a
/// closing `1002 }` ended it. The name and opening brace are looked for together: a loose string
/// that only reads `<name>` starts no list and does not hide a list after it.
fn find_xdata_list<'a>(x: &'a [Tag], name: &str) -> Option<(&'a [Tag], bool)> {
    let at = x.windows(2).position(|w| matches!(w, [n, open] if is_list_name(n, name) && is_brace(open, "{")))?;
    let body = x.get(at + 2..)?;
    let (len, closed) = xdata_list_body(body);
    Some((body.get(..len)?, closed))
}

/// The groups inside the first list `1000 <name>` `1002 {` … `1002 }` of an xdata run (nested
/// braces kept). The name and the opening brace are looked for together: a string that only
/// reads `<name>`, with no brace after it, starts no list and does not hide a list after it.
pub(crate) fn xdata_list<'a>(x: &'a [Tag], name: &str) -> &'a [Tag] {
    find_xdata_list(x, name).map_or(&[], |(body, _)| body)
}

/// Move the name strings held at brace depth `depth` or deeper from `held` to the end of `kept`,
/// in the order they had. `held` is in order of depth, so those are its last ones: only they are
/// looked at, and a call that releases nothing costs one comparison.
fn release_held(held: &mut Vec<(usize, Tag)>, depth: usize, kept: &mut Vec<Tag>) {
    let from = held.len() - held.iter().rev().take_while(|(d, _)| *d >= depth).count();
    kept.extend(held.drain(from..).map(|(_, t)| t));
}

/// Remove every list `1000 <name>` `1002 {` … `1002 }` from an xdata run, each with its name
/// group and braces: the lists [`xdata_list`] reads, so what is modelled from one is not kept
/// raw beside it. Which groups make a list is read from the run as given: a name group with the
/// opening brace right after it. Every other group stays, a string that only reads `<name>` too.
///
/// What is left holds no such list. Where a removed list stood between a name string and an
/// opening brace, the two would read as a list once written next to each other; the string then
/// goes behind that group and the groups in braces right after it, to the first place where no
/// opening brace follows it. It stays inside the braces it stood in, so every group keeps its
/// nesting, and the groups in the braces stay where they are. One pass over the run.
pub(crate) fn remove_xdata_lists(x: &mut Vec<Tag>, name: &str) {
    let mut kept: Vec<Tag> = Vec::with_capacity(x.len());
    // Name strings that a removal left in front of an opening brace, each with the brace depth
    // it stood at, until a group that is no opening brace comes at that depth.
    let mut held: Vec<(usize, Tag)> = Vec::new();
    // How many braces are open around the next group.
    let mut depth = 0usize;
    // Whether a list was removed right after the last group kept.
    let mut joined = false;
    let mut rest = x.as_slice();
    while let Some((t, after)) = rest.split_first() {
        rest = after;
        let open = is_brace(t, "{");
        if open && kept.last().is_some_and(|n| is_list_name(n, name)) {
            if !joined {
                kept.pop();
                let (len, closed) = xdata_list_body(rest);
                rest = rest.get(len + usize::from(closed)..).unwrap_or(&[]);
                joined = true;
                continue;
            }
            // The names were no list's in the run as given: keep them, away from the brace.
            let names = kept.iter().rev().take_while(|n| is_list_name(n, name)).count();
            held.extend(kept.drain(kept.len() - names..).map(|n| (depth, n)));
        }
        if open {
            depth += 1;
        } else {
            // Before the brace that closes their group, or before any other group there.
            release_held(&mut held, depth, &mut kept);
            if is_brace(t, "}") {
                depth = depth.saturating_sub(1);
            }
        }
        kept.push(t.clone());
        joined = false;
    }
    release_held(&mut held, 0, &mut kept);
    *x = kept;
}

/// Owner handle of a record: the first 330 outside `102 {…}` groups.
pub(crate) fn owner(tags: &[Tag]) -> Option<String> {
    let mut in_group = false;
    for t in tags {
        match t.code {
            102 => in_group = t.str().trim_start().starts_with('{'),
            330 if !in_group => return Some(t.str()),
            c if c >= 1000 => return None,
            _ => {}
        }
    }
    None
}

/// The name of the list in a dimension's or leader's `ACAD` xdata that holds its overrides.
pub(crate) const DSTYLE_LIST: &str = "DSTYLE";

/// Per-dimension (and per-leader) overrides from the `ACAD` "DSTYLE" xdata: `1070 <code>`
/// followed by the value.
pub(crate) fn read_dstyle(
    tags: &[Tag],
    styles: &HashMap<String, String>,
    blocks: &HashMap<String, String>,
    ltypes: &HashMap<String, String>,
) -> serde_json::Map<String, Value> {
    read_dimvar_list(xdata_list(xdata(tags, "ACAD"), DSTYLE_LIST), styles, blocks, ltypes)
}

/// A style's [`NEWER_CODES`] variables from its `CADCRAFT` "DIMVARS" xdata.
pub(crate) fn read_newer_dimvars(
    tags: &[Tag],
    styles: &HashMap<String, String>,
    blocks: &HashMap<String, String>,
    ltypes: &HashMap<String, String>,
) -> serde_json::Map<String, Value> {
    read_dimvar_list(xdata_list(xdata(tags, APP), DIMVARS_LIST), styles, blocks, ltypes)
}

/// `1070 <code>` / value pairs of dimension variables.
fn read_dimvar_list(
    list: &[Tag],
    styles: &HashMap<String, String>,
    blocks: &HashMap<String, String>,
    ltypes: &HashMap<String, String>,
) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    let mut it = list.iter().take(MAX_XDATA_ITEMS * 2);
    while let Some(t) = it.next() {
        if t.code != 1070 {
            continue;
        }
        let code = t.i64();
        let Some(v) = it.next() else { break };
        let Some((field, kind)) = i32::try_from(code).ok().and_then(dim_field) else { continue };
        if let Some(val) = decode(kind, v, styles, blocks, ltypes).and_then(|j| canonical(field, &j)) {
            out.insert(field.to_string(), val);
        }
    }
    out
}

/// Xdata list of the true colours among dimension variables, whose groups only hold an index.
const DIMRGB_LIST: &str = "DIMRGB";

/// The RGB of a dimension variable's value (the JSON of a [`Color`]) that is a true colour.
fn true_color(v: &Value) -> Option<Rgb> {
    if let Ok(Color::True(rgb)) = serde_json::from_value(v.clone()) { Some(rgb) } else { None }
}

/// The true colours among a style's or an object's dimension variables, as CADCraft xdata:
/// `1000 DIMRGB`, `1002 {`, then per colour `1070 code` and `1000 r,g,b`, `1002 }`. Nothing
/// without one.
pub(crate) fn true_colors_xdata(fields: &serde_json::Map<String, Value>) -> Vec<Tag> {
    let mut list = Vec::new();
    for (k, v) in fields {
        let Some((field, (code, K::Color))) = DimStyle::field_name(k).and_then(|f| Some((f, dim_code(f)?))) else { continue };
        if let Some(rgb) = canonical(field, v).as_ref().and_then(true_color) {
            list.extend([Tag::i(1070, i64::from(code)), Tag::s(1000, Color::True(rgb).name())]);
        }
    }
    if list.is_empty() {
        return list;
    }
    [Tag::s(1000, DIMRGB_LIST), Tag::s(1002, "{")].into_iter().chain(list).chain([Tag::s(1002, "}")]).collect()
}

/// Give the colours in `fields` the true colours [`true_colors_xdata`] wrote. A colour whose group
/// no longer holds the index nearest to the true colour was changed by another program and stays.
pub(crate) fn restore_true_colors(tags: &[Tag], fields: &mut serde_json::Map<String, Value>) {
    let list = xdata_list(xdata(tags, APP), DIMRGB_LIST);
    let list = list.get(..list.len().min(MAX_XDATA_ITEMS)).unwrap_or(&[]);
    for [code, color] in list.as_chunks::<2>().0 {
        if code.code != 1070 || color.code != 1000 {
            continue;
        }
        let Some((field, K::Color)) = i32::try_from(code.i64()).ok().and_then(dim_field) else { continue };
        let Some(color @ Color::True(_)) = Color::parse(&color.str()) else { continue };
        let index = serde_json::to_value(Color::from_aci(color.to_aci())).ok();
        if let (true, Ok(v)) = (fields.get(field) == index.as_ref(), serde_json::to_value(color)) {
            fields.insert(field.to_string(), v);
        }
    }
}

/// Xdata list on the current dimension style: the codes of the colours the drawing overrides it with
/// that its header holds as the index of the style's own true colour.
const DIMSET_LIST: &str = "DIMSET";

/// `1000 DIMSET`, `1002 {`, `1070 code`…, `1002 }`: the colours among the drawing's overrides of its
/// current style that [`drop_rounded_dim_colors`] would take for the style's. Nothing without one.
pub(crate) fn set_dim_colors_xdata(d: &cadcraft_doc::Drawing, style: &DimStyle) -> Vec<Tag> {
    let Ok(own) = serde_json::to_value(style) else { return Vec::new() };
    let mut list = Vec::new();
    for (field, value) in d.dim_overrides() {
        let Some((code, K::Color)) = dim_code(&field) else { continue };
        let Ok(color) = serde_json::from_value::<Color>(value) else { continue };
        if own.get(&field).and_then(true_color).is_some_and(|rgb| i64::from(nearest_aci(rgb)) == i64::from(color.to_aci())) {
            list.push(Tag::i(1070, i64::from(code)));
        }
    }
    if list.is_empty() {
        return list;
    }
    [Tag::s(1000, DIMSET_LIST), Tag::s(1002, "{")].into_iter().chain(list).chain([Tag::s(1002, "}")]).collect()
}

/// The fields in a style's [`set_dim_colors_xdata`].
pub(crate) fn read_set_dim_colors(tags: &[Tag]) -> Vec<&'static str> {
    let list = xdata_list(xdata(tags, APP), DIMSET_LIST).iter().take(DIM_CODES.len());
    list.filter(|t| t.code == 1070).filter_map(|t| Some(dim_field(i32::try_from(t.i64()).ok()?)?.0)).collect()
}

/// Remove the header's dimension colours that are the index nearest to the current style's true
/// colour: the header has no room for the true colour, and the index would read as an override of
/// the style ([`Drawing::dim_overrides`]). Not those in `set`, by the style's name in upper case:
/// they are overrides ([`set_dim_colors_xdata`]).
///
/// [`Drawing::dim_overrides`]: cadcraft_doc::Drawing::dim_overrides
pub(crate) fn drop_rounded_dim_colors(d: &mut cadcraft_doc::Drawing, set: &HashMap<String, Vec<&'static str>>) {
    let Some(style) = d.dim_style(&d.header.str("DIMSTYLE", "Standard")) else { return };
    let set = set.get(&style.name.to_ascii_uppercase());
    let Ok(style) = serde_json::to_value(style) else { return };
    for (var, field) in cadcraft_doc::DIMVARS {
        if set.is_some_and(|s| s.contains(field)) {
            continue;
        }
        let Some(rgb) = style.get(*field).and_then(true_color) else { continue };
        if d.header.get(var).and_then(cadcraft_doc::HVal::as_i64) == Some(i64::from(nearest_aci(rgb))) {
            d.header.vars.remove(*var);
        }
    }
}

/// Xdata marker of the paper-space viewport (id 1) the writer adds to layouts that have none;
/// CADCraft keeps that viewport implicit, so the reader drops it.
pub(crate) const PAPER_VIEW: &str = "PAPERVIEW";

/// True for a VIEWPORT record carrying the [`PAPER_VIEW`] marker as the first string of its CADCraft
/// xdata, where the writer puts it. Later strings are layer names (VPFROZEN, VPCOLORS), so a layer
/// called PAPERVIEW does not count.
pub(crate) fn is_paper_view(tags: &[Tag]) -> bool {
    xdata(tags, APP).iter().find(|t| t.code == 1000).is_some_and(|t| t.str().trim().eq_ignore_ascii_case(PAPER_VIEW))
}

/// Snap kinds in CADCraft's ASSOC xdata.
fn snap_code(s: &AssocSnap) -> i64 {
    match s {
        AssocSnap::Start => 0,
        AssocSnap::End => 1,
        AssocSnap::Mid => 2,
        AssocSnap::Center => 3,
        AssocSnap::OnCircle { .. } => 4,
        AssocSnap::Intersection { .. } => 5,
        AssocSnap::Vertex { .. } => 6,
        AssocSnap::SegmentCenter { .. } => 7,
        AssocSnap::OnSegment { .. } => 8,
    }
}

/// A vertex or segment number as a 32-bit xdata integer.
fn index_group(i: usize) -> i64 {
    i64::try_from(i).unwrap_or(i64::from(i32::MAX)).min(i64::from(i32::MAX))
}

/// Exact associativity as CADCraft xdata groups: per link `1000 point`, `1005 object`,
/// `1070 snap` and the snap's arguments (`1040 angle`, `1005 other object`, `1071 vertex or segment`).
pub(crate) fn assoc_xdata(assoc: &[DimAssoc]) -> Vec<Tag> {
    let mut v = vec![Tag::s(1000, "ASSOC"), Tag::s(1002, "{")];
    for a in assoc {
        v.push(Tag::s(1002, "{"));
        v.push(Tag::s(1000, a.point.clone()));
        v.push(Tag::s(1005, a.handle.hex()));
        v.push(Tag::i(1070, snap_code(&a.snap)));
        match &a.snap {
            AssocSnap::OnCircle { angle } => v.push(Tag::f(1040, *angle)),
            AssocSnap::Intersection { other } => v.push(Tag::s(1005, other.hex())),
            AssocSnap::Vertex { index } => v.push(Tag::i(1071, index_group(*index))),
            AssocSnap::SegmentCenter { segment } => v.push(Tag::i(1071, index_group(*segment))),
            AssocSnap::OnSegment { segment, angle } => v.extend([Tag::i(1071, index_group(*segment)), Tag::f(1040, *angle)]),
            _ => {}
        }
        v.push(Tag::s(1002, "}"));
    }
    v.push(Tag::s(1002, "}"));
    v
}

/// An arc-length dimension as CADCraft xdata: `1000 ARCLEN`, `1002 {`, the arc centre as an xdata
/// point (`1010`/`1020`/`1030`), `1002 }`. The record itself stays a standard aligned dimension
/// (DXF has no arc-length DIMENSION type), so other programs still read it.
pub(crate) fn arclen_xdata(center: cadcraft_geom::Vec3) -> Vec<Tag> {
    vec![Tag::s(1000, "ARCLEN"), Tag::s(1002, "{"), Tag::f(1010, center.x), Tag::f(1020, center.y), Tag::f(1030, center.z), Tag::s(1002, "}")]
}

/// Dimension marks as CADCraft xdata (`1000 MARKS`, `1002 {`, items, `1002 }`): `1000 JOGLINE`
/// and a point; `1000 JOGGED`, the centre and the jog point; `1000 BREAK`, a point, `1040` size
/// and `1070` auto; `1000 INSPECT`, `1070` shape, `1000` label and `1000` rate. Points are
/// `1010/1020/1030`. The oblique angle is the standard group 52 instead.
pub(crate) fn marks_xdata(m: &cadcraft_doc::DimMarks) -> Vec<Tag> {
    let pt = |v: &mut Vec<Tag>, p: cadcraft_geom::Vec3| v.extend([Tag::f(1010, p.x), Tag::f(1020, p.y), Tag::f(1030, p.z)]);
    let mut v = Vec::new();
    if let Some(j) = m.jog_line {
        v.push(Tag::s(1000, "JOGLINE"));
        pt(&mut v, j);
    }
    if let Some(j) = &m.jogged {
        v.push(Tag::s(1000, "JOGGED"));
        pt(&mut v, j.center);
        pt(&mut v, j.jog);
    }
    for b in m.breaks.iter().take(MAX_XDATA_ITEMS / 8) {
        v.push(Tag::s(1000, "BREAK"));
        pt(&mut v, b.at);
        v.extend([Tag::f(1040, b.size), Tag::i(1070, i64::from(b.auto))]);
    }
    if let Some(i) = &m.inspect {
        v.extend([Tag::s(1000, "INSPECT"), Tag::i(1070, i64::from(i.shape)), Tag::s(1000, i.label.clone()), Tag::s(1000, i.rate.clone())]);
    }
    if v.is_empty() {
        return v;
    }
    let mut out = vec![Tag::s(1000, "MARKS"), Tag::s(1002, "{")];
    out.extend(v);
    out.push(Tag::s(1002, "}"));
    out
}

/// The marks written by [`marks_xdata`] (no oblique angle); empty for other writers. Damaged
/// items are skipped.
pub(crate) fn read_marks(tags: &[Tag]) -> cadcraft_doc::DimMarks {
    let list = xdata_list(xdata(tags, APP), "MARKS");
    let list = list.get(..list.len().min(MAX_XDATA_ITEMS)).unwrap_or(&[]);
    let mut m = cadcraft_doc::DimMarks::default();
    let num = |i: usize, code: i32| list.get(i).filter(|t| t.code == code).map(Tag::f64).filter(|x| x.is_finite());
    let point = |i: usize| Some(cadcraft_geom::Vec3::new(num(i, 1010)?, num(i + 1, 1020)?, num(i + 2, 1030)?));
    let text = |i: usize| list.get(i).filter(|t| t.code == 1000).map(Tag::str);
    for (i, t) in list.iter().enumerate() {
        if t.code != 1000 {
            continue;
        }
        match t.str().as_str() {
            "JOGLINE" => m.jog_line = point(i + 1).or(m.jog_line),
            "JOGGED" => {
                if let (Some(center), Some(jog)) = (point(i + 1), point(i + 4)) {
                    m.jogged = Some(cadcraft_doc::JoggedRadius { center, jog });
                }
            }
            "BREAK" => {
                let size = list.get(i + 4).filter(|t| t.code == 1040).map(Tag::f64).filter(|x| x.is_finite() && *x > 0.0);
                let auto = list.get(i + 5).filter(|t| t.code == 1070).is_some_and(|t| t.i64() != 0);
                if let (Some(at), Some(size)) = (point(i + 1), size) {
                    m.breaks.push(cadcraft_doc::DimBreak { at, size, auto });
                }
            }
            "INSPECT" => {
                let shape = list.get(i + 1).filter(|t| t.code == 1070).and_then(|t| u8::try_from(t.i64()).ok()).filter(|s| *s <= 2);
                if let (Some(shape), Some(label), Some(rate)) = (shape, text(i + 2), text(i + 3)) {
                    m.inspect = Some(cadcraft_doc::Inspection { shape, label, rate });
                }
            }
            _ => {}
        }
    }
    m
}

/// The arc centre written by [`arclen_xdata`]; None for other dimensions and other writers.
pub(crate) fn read_arclen(tags: &[Tag]) -> Option<cadcraft_geom::Vec3> {
    let list = xdata_list(xdata(tags, APP), "ARCLEN");
    let g = |c: i32| list.iter().find(|t| t.code == c).map(Tag::f64).filter(|v| v.is_finite());
    Some(cadcraft_geom::Vec3::new(g(1010)?, g(1020)?, g(1030).unwrap_or(0.0)))
}

const TEXT_INSIDE_BEFORE_LIST: &str = "TIXBEFORE";

/// The saved `DIMTIX` state from `DIMTEDIT` Left/Center/Right (`none`, `false`, or `true`) as
/// CADCraft xdata (`1000 TIXBEFORE`, `1002 {`, `1000 <state>`, `1002 }`), written only while
/// `textInside` is effectively overridden to `true`.
pub(crate) fn text_inside_before_xdata(overrides: &serde_json::Map<String, Value>) -> Vec<Tag> {
    let Some(before) = overrides.get(cadcraft_doc::Dimension::TEXT_INSIDE_BEFORE) else {
        return Vec::new();
    };
    let is_inside = overrides.iter().rfind(|(k, _)| DimStyle::field_name(k) == Some("textInside")).and_then(|(_, v)| canonical("textInside", v))
        == Some(Value::Bool(true));
    if !is_inside {
        return Vec::new();
    }
    let state = if before.is_null() {
        "none"
    } else {
        match canonical("textInside", before).and_then(|v| v.as_bool()) {
            Some(false) => "false",
            Some(true) => "true",
            None => return Vec::new(),
        }
    };
    vec![Tag::s(1000, TEXT_INSIDE_BEFORE_LIST), Tag::s(1002, "{"), Tag::s(1000, state), Tag::s(1002, "}")]
}

/// The saved `DIMTIX` state written by [`text_inside_before_xdata`]; `None` when absent or
/// damaged.
pub(crate) fn read_text_inside_before(tags: &[Tag]) -> Option<Value> {
    let (list, true) = find_xdata_list(xdata(tags, APP), TEXT_INSIDE_BEFORE_LIST)? else { return None };
    let [t] = list else { return None };
    if t.code != 1000 {
        return None;
    }
    match t.str().as_str() {
        "none" => Some(Value::Null),
        "false" => Some(Value::Bool(false)),
        "true" => Some(Value::Bool(true)),
        _ => None,
    }
}

/// A viewport's frozen layer names as CADCraft xdata: `1000 VPFROZEN`, `1002 {`, one `1000` per layer, `1002 }`.
pub(crate) fn frozen_xdata(layers: &[String]) -> Vec<Tag> {
    let mut v = vec![Tag::s(1000, "VPFROZEN"), Tag::s(1002, "{")];
    v.extend(layers.iter().map(|l| Tag::s(1000, l.clone())));
    v.push(Tag::s(1002, "}"));
    v
}

/// The frozen layer names written by [`frozen_xdata`]; empty for files from other writers.
pub(crate) fn read_frozen(tags: &[Tag]) -> Vec<String> {
    let list = xdata_list(xdata(tags, APP), "VPFROZEN");
    list.iter().take(MAX_XDATA_ITEMS).filter(|t| t.code == 1000).map(Tag::str).collect()
}

/// A viewport's layer colour overrides as CADCraft xdata: `1000 VPCOLORS`, `1002 {`, then per override
/// `1000 layer` and `1000 colour` (the [`Color::name`] text, which keeps true colours), `1002 }`.
pub(crate) fn layer_colors_xdata(colors: &[(String, Color)]) -> Vec<Tag> {
    let mut v = vec![Tag::s(1000, "VPCOLORS"), Tag::s(1002, "{")];
    for (layer, color) in colors {
        v.push(Tag::s(1000, layer.clone()));
        v.push(Tag::s(1000, color.name()));
    }
    v.push(Tag::s(1002, "}"));
    v
}

/// The overrides written by [`layer_colors_xdata`]; empty for files from other writers, bad pairs are skipped.
pub(crate) fn read_layer_colors(tags: &[Tag]) -> Vec<(String, Color)> {
    let list = xdata_list(xdata(tags, APP), "VPCOLORS");
    let names: Vec<String> = list.iter().take(MAX_XDATA_ITEMS * 2).filter(|t| t.code == 1000).map(Tag::str).collect();
    names.as_chunks::<2>().0.iter().filter_map(|[name, color]| Some((name.clone(), Color::parse(color)?))).collect()
}

/// A viewport's named and base UCS as CADCraft xdata: `1000 VPUCS`, `1002 {`, `1000 named`,
/// `1000 base` (empty for none), `1002 }`. Groups 345 and 346 say the same, but the DWG bridge
/// drops them.
pub(crate) fn ucs_xdata(named: Option<&str>, base: Option<&str>) -> Vec<Tag> {
    vec![Tag::s(1000, "VPUCS"), Tag::s(1002, "{"), Tag::s(1000, named.unwrap_or_default()), Tag::s(1000, base.unwrap_or_default()), Tag::s(1002, "}")]
}

/// The named and base UCS written by [`ucs_xdata`]; `(None, None)` for files from other writers.
pub(crate) fn read_ucs_names(tags: &[Tag]) -> (Option<String>, Option<String>) {
    let list = xdata_list(xdata(tags, APP), "VPUCS");
    let mut names = list.iter().filter(|t| t.code == 1000).map(Tag::str).map(|s| Some(s).filter(|s| !s.trim().is_empty()));
    (names.next().flatten(), names.next().flatten())
}

/// A copy of a viewport's unmodelled groups ([`cadcraft_doc::Viewport::extra`]) that aren't
/// references, as CADCraft xdata: `1000 VPEXTRA`, `1002 {`, then per group `1000 code` and
/// `1000 value`, `1002 }`. The groups themselves are in the record; the DWG bridge drops some
/// of them (the plot style sheet, shade plot and lighting), and this copy brings them back.
pub(crate) fn extra_xdata(extra: &[cadcraft_doc::RawTag]) -> Vec<Tag> {
    let mut v = vec![Tag::s(1000, "VPEXTRA"), Tag::s(1002, "{")];
    for t in extra.iter().filter(|t| !crate::dxf_raw::is_pointer(t.code)) {
        v.push(Tag::s(1000, t.code.to_string()));
        v.push(Tag::s(1000, t.value.clone()));
    }
    v.push(Tag::s(1002, "}"));
    v
}

/// The groups written by [`extra_xdata`]; empty for files from other writers, bad pairs skipped.
pub(crate) fn read_extra(tags: &[Tag]) -> Vec<(i32, String)> {
    let list = xdata_list(xdata(tags, APP), "VPEXTRA");
    let items: Vec<String> = list.iter().take(MAX_XDATA_ITEMS * 2).filter(|t| t.code == 1000).map(Tag::str).collect();
    items.as_chunks::<2>().0.iter().filter_map(|[code, value]| Some((code.trim().parse::<i32>().ok()?, value.clone()))).collect()
}

const POINT_NAMES: [&str; 5] = ["defpt", "p13", "p14", "p15", "p16"];

/// Associativity links from CADCraft xdata; malformed links are skipped.
pub(crate) fn read_assoc(tags: &[Tag]) -> Vec<DimAssoc> {
    let list = xdata_list(xdata(tags, APP), "ASSOC");
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(t) = list.get(i) {
        if out.len() >= MAX_XDATA_ITEMS {
            break;
        }
        i += 1;
        if !(t.code == 1002 && t.str().trim() == "{") {
            continue;
        }
        let end = list.get(i..).and_then(|r| r.iter().position(|x| x.code == 1002)).map(|p| i + p).unwrap_or(list.len());
        let body = list.get(i..end).unwrap_or(&[]);
        i = end + 1;
        let point = body.iter().find(|x| x.code == 1000).map(Tag::str).unwrap_or_default();
        let Some(point) = POINT_NAMES.iter().find(|p| **p == point.trim()) else { continue };
        let handles: Vec<Handle> = body.iter().filter(|x| x.code == 1005).filter_map(|x| Handle::parse_hex(&x.str())).collect();
        let Some(&handle) = handles.first() else { continue };
        let Some(code) = body.iter().find(|x| x.code == 1070).map(Tag::i64) else { continue };
        let angle = || body.iter().find(|x| x.code == 1040).map(Tag::f64).filter(|a| a.is_finite());
        let index = || body.iter().find(|x| x.code == 1071).and_then(|x| usize::try_from(x.i64()).ok());
        let snap = match code {
            0 => AssocSnap::Start,
            1 => AssocSnap::End,
            2 => AssocSnap::Mid,
            3 => AssocSnap::Center,
            4 => match angle() {
                Some(angle) => AssocSnap::OnCircle { angle },
                None => continue,
            },
            5 => match handles.get(1) {
                Some(&other) => AssocSnap::Intersection { other },
                None => continue,
            },
            6 => match index() {
                Some(index) => AssocSnap::Vertex { index },
                None => continue,
            },
            7 => match index() {
                Some(segment) => AssocSnap::SegmentCenter { segment },
                None => continue,
            },
            8 => match index().zip(angle()) {
                Some((segment, angle)) => AssocSnap::OnSegment { segment, angle },
                None => continue,
            },
            _ => continue,
        };
        out.push(DimAssoc { point: point.to_string(), handle, snap });
    }
    out
}

/// The parametric payload stored in the `CADCRAFT_CONSTRAINTS` XRECORD.
#[derive(Serialize, Deserialize)]
struct Payload {
    version: u32,
    #[serde(default)]
    constraints: Vec<Constraint>,
    #[serde(default)]
    parametric: Parametric,
}

/// JSON chunks (≤ 250 characters) for the constraint XRECORD, or `None` when the drawing has
/// no parametric data.
pub(crate) fn constraint_chunks(constraints: &[Constraint], parametric: &Parametric) -> Option<Vec<String>> {
    if constraints.is_empty() && *parametric == Parametric::default() {
        return None;
    }
    let json = serde_json::to_string(&Payload { version: 1, constraints: constraints.to_vec(), parametric: parametric.clone() }).ok()?;
    Some(json_chunks(&json))
}

/// JSON text split into XRECORD strings of at most 250 characters. Backslashes are written as
/// `\u005c` so no chunk contains a DXF `\U+` escape.
fn json_chunks(json: &str) -> Vec<String> {
    let mut safe = String::with_capacity(json.len());
    let mut it = json.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('\\') => safe.push_str("\\u005c"),
                Some(n) => {
                    safe.push('\\');
                    safe.push(n);
                }
                None => safe.push('\\'),
            }
        } else {
            safe.push(c);
        }
    }
    let chars: Vec<char> = safe.chars().collect();
    chars.chunks(250).map(|c| c.iter().collect()).collect()
}

/// JSON text, escaped as by [`json_chunks`], split into `1000` strings that stay within the 255
/// bytes of a DWG before 2007 even when characters outside its code page are written as
/// `\U+XXXX` escapes.
pub(crate) fn xdata_chunks(json: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut cur, mut cost) = (String::new(), 0usize);
    for c in json_chunks(json).concat().chars() {
        let n = if c.is_ascii() { 1 } else { 7 * c.len_utf16() };
        if cost + n > 240 {
            out.push(std::mem::take(&mut cur));
            cost = 0;
        }
        cur.push(c);
        cost += n;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// An associative array's parameters as CADCraft xdata on its block record: `1000 ARRAY`,
/// `1002 {`, the JSON text in `1000` strings ([`xdata_chunks`]), the handles of the blocks it names
/// (`1005`, in the order of [`array_blocks`], `0` for one that `handle` doesn't find), `1002 }`. A DWG
/// keeps the handles but not the numbers of unnamed blocks (`*U4`), which it is given anew when
/// opened.
pub(crate) fn array_xdata(p: &ArrayParams, handle: impl Fn(&str) -> Option<String>) -> Vec<Tag> {
    let Ok(json) = serde_json::to_string(p) else { return Vec::new() };
    let mut v = vec![Tag::s(1000, "ARRAY"), Tag::s(1002, "{")];
    v.extend(xdata_chunks(&json).into_iter().map(|c| Tag::s(1000, c)));
    v.extend(array_blocks(p).into_iter().map(|n| Tag::s(1005, handle(n).unwrap_or_else(|| "0".into()))));
    v.push(Tag::s(1002, "}"));
    v
}

/// The blocks array parameters name, each once: the source, then those of the replaced items.
fn array_blocks(p: &ArrayParams) -> Vec<&str> {
    let mut seen = std::collections::HashSet::new();
    std::iter::once(&p.source)
        .chain(p.replaced.iter().map(|r| &r.block))
        .map(String::as_str)
        .filter(|n| seen.insert(n.to_ascii_uppercase()))
        .collect()
}

/// Give the unnamed blocks that array parameters `p` name the names they have in this file:
/// `handles` are those [`array_xdata`] wrote, `name` finds a block by its handle. A block it doesn't
/// find keeps its name, and so do all of them in a file saved without the handles.
pub(crate) fn follow_array_blocks<'a>(p: &mut ArrayParams, handles: &[String], name: impl Fn(&str) -> Option<&'a String>) {
    let blocks = array_blocks(p);
    if blocks.len() != handles.len() {
        return;
    }
    let now: HashMap<String, String> = blocks
        .iter()
        .zip(handles)
        .filter(|(old, _)| old.starts_with('*'))
        .filter_map(|(old, h)| Some((old.to_ascii_uppercase(), name(h).filter(|n| n.starts_with('*'))?.clone())))
        .collect();
    for n in std::iter::once(&mut p.source).chain(p.replaced.iter_mut().map(|r| &mut r.block)) {
        if let Some(to) = now.get(&n.to_ascii_uppercase()) {
            n.clone_from(to);
        }
    }
}

/// The array parameters written by [`array_xdata`] and the handles of the blocks they name; `None`
/// for other records and for parameters that are not usable.
pub(crate) fn read_array(tags: &[Tag]) -> Option<(ArrayParams, Vec<String>)> {
    let list = xdata_list(xdata(tags, APP), "ARRAY");
    let mut text = String::new();
    for t in list.iter().take(MAX_XDATA_ITEMS).filter(|t| t.code == 1000) {
        text.push_str(&t.str());
    }
    let p: ArrayParams = serde_json::from_str(&text).ok()?;
    let handles = list.iter().filter(|t| t.code == 1005).map(|t| t.str().trim().to_ascii_uppercase()).collect();
    p.is_valid().then_some((p, handles))
}

/// The saved layer states stored in the `CADCRAFT_LAYERSTATES` XRECORD.
#[derive(Serialize, Deserialize)]
struct LayerStatesPayload {
    version: u32,
    #[serde(default)]
    states: Vec<LayerState>,
}

/// JSON chunks for the layer states XRECORD, or `None` when the drawing has no saved layer
/// states.
pub(crate) fn layer_state_chunks(states: &[LayerState]) -> Option<Vec<String>> {
    if states.is_empty() {
        return None;
    }
    let json = serde_json::to_string(&LayerStatesPayload { version: 1, states: states.to_vec() }).ok()?;
    Some(json_chunks(&json))
}

/// Parse the layer states XRECORD text; `None` when it is not a payload we understand.
pub(crate) fn parse_layer_states(text: &str) -> Option<Vec<LayerState>> {
    if text.len() > MAX_PAYLOAD {
        return None;
    }
    let p: LayerStatesPayload = serde_json::from_str(text).ok()?;
    if p.version != 1 || p.states.len() > MAX_LAYER_STATES {
        return None;
    }
    Some(p.states)
}

/// The drawing's plot style tables stored in the `CADCRAFT_PLOTSTYLES` XRECORD and the records
/// `CADCRAFT_PLOTSTYLES_2`, `_3`… after it.
///
/// Version 2 marks a record whose tables hold exact `#RRGGBB` entries, which a build that reads
/// version 1 only would drop. Such a build reads the first record alone, and what it doesn't read
/// is gone once it saves the drawing. So the tables without those entries come first, as version
/// 1, and the others go in records of their own after them. (A version 2 record can also hold
/// tables without exact entries: every record was once marked so when one table had them or there
/// were several records, and a table named like an earlier one with them still follows it there.)
#[derive(Deserialize)]
struct PlotStylesPayload {
    version: u32,
    #[serde(default)]
    tables: Vec<PlotStyleTable>,
}

/// [`PlotStylesPayload`] as written, borrowing its tables.
#[derive(Serialize)]
struct PlotStylesOut<'a> {
    version: u32,
    tables: &'a [&'a PlotStyleTable],
}

/// Version of a plot style payload that needs a reader which knows exact RGB entries.
const PLOT_STYLES_VERSION_RGB: u32 = 2;

/// The key of the `n`th (from 1) XRECORD of plot style tables.
pub(crate) fn plot_styles_key(n: usize) -> String {
    if n <= 1 { PLOT_STYLES_KEY.to_string() } else { format!("{PLOT_STYLES_KEY}_{n}") }
}

/// The text chunks of each XRECORD that holds the drawing's plot style tables, in order (none
/// when the drawing keeps none): the tables without exact RGB entries, then those with them and
/// any later table of the same name as one of those. Each record is no longer than the
/// [`MAX_PAYLOAD`] the reader accepts, so the tables go on in a further record rather than being
/// refused together. A table that alone would not fit (none does within the caps of a sanitized
/// table) is left out, as is one without a name, which the reader drops. Only the first
/// [`MAX_PLOT_STYLE_TABLES`] of the rest are written, as many as are read back.
pub(crate) fn plot_style_records(tables: &[PlotStyleTable]) -> Vec<Vec<String>> {
    plot_style_records_within(tables, MAX_PAYLOAD)
}

fn plot_style_records_within(tables: &[PlotStyleTable], budget: usize) -> Vec<Vec<String>> {
    // `{"version":2,"tables":[` and `]}`, with room to spare.
    const FRAME: usize = 40;
    let room = budget.saturating_sub(FRAME);
    // Of two tables with one name the first is used, so one named like an earlier table with exact
    // entries stays after it, in a version 2 record. The app makes no such pair; a file can hold it.
    let mut exact = std::collections::HashSet::new();
    let mut ordered: Vec<(u32, usize, &PlotStyleTable)> = Vec::with_capacity(tables.len().min(MAX_PLOT_STYLE_TABLES));
    // The reader keeps this many of the tables it can read, so they are chosen, in the drawing's
    // order and before the order changes. One it drops (no name) or that is left out below (too
    // big for a record) takes no place among them.
    for table in tables {
        if table.name.trim().is_empty() {
            continue;
        }
        let Ok(json) = serde_json::to_string(table) else { continue };
        // As the reader sees it, with its separating comma.
        let cost = json_chunks(&json).iter().map(String::len).sum::<usize>() + 1;
        if cost > room {
            continue;
        }
        if ordered.len() == MAX_PLOT_STYLE_TABLES {
            break;
        }
        // The name as the reader will have it (trimmed, at most 255 characters), which is what a
        // page setup's name is compared with, ignoring ASCII case.
        let name = table.name.trim().chars().take(255).collect::<String>().to_ascii_uppercase();
        if table.has_rgb_entries() || exact.contains(&name) {
            exact.insert(name);
            ordered.push((PLOT_STYLES_VERSION_RGB, cost, table));
        } else {
            ordered.push((1, cost, table));
        }
    }
    ordered.sort_by_key(|(version, ..)| *version);
    let mut groups: Vec<(u32, Vec<&PlotStyleTable>)> = Vec::new();
    let mut size = 0usize;
    for (version, cost, table) in ordered {
        match groups.last_mut() {
            Some((v, group)) if *v == version && size + cost <= room => {
                group.push(table);
                size += cost;
            }
            _ => {
                groups.push((version, vec![table]));
                size = cost;
            }
        }
    }
    groups
        .iter()
        .filter_map(|(version, group)| serde_json::to_string(&PlotStylesOut { version: *version, tables: group }).ok())
        .map(|json| json_chunks(&json))
        .collect()
}

/// Parse the plot style tables XRECORD text (tables sanitized); `None` when it is not a
/// payload we understand.
pub(crate) fn parse_plot_styles(text: &str) -> Option<Vec<PlotStyleTable>> {
    if text.len() > MAX_PAYLOAD {
        return None;
    }
    let p: PlotStylesPayload = serde_json::from_str(text).ok()?;
    if !(1..=PLOT_STYLES_VERSION_RGB).contains(&p.version) || p.tables.len() > MAX_PLOT_STYLE_TABLES {
        return None;
    }
    Some(p.tables.into_iter().map(PlotStyleTable::sanitized).filter(|t| !t.name.is_empty()).collect())
}

/// The drawing's plot style tables from every record of them: `text_of` gives the text of the
/// XRECORD with a key. `None` when the first record is missing or not understood; a later record
/// that is not understood is left out. At most [`MAX_PLOT_STYLE_TABLES`] tables are kept.
pub(crate) fn read_plot_style_records(mut text_of: impl FnMut(&str) -> Option<String>) -> Option<Vec<PlotStyleTable>> {
    let mut tables = parse_plot_styles(&text_of(&plot_styles_key(1))?)?;
    let mut n = 2;
    while tables.len() < MAX_PLOT_STYLE_TABLES
        && let Some(text) = text_of(&plot_styles_key(n))
    {
        tables.extend(parse_plot_styles(&text).unwrap_or_default());
        n += 1;
    }
    tables.truncate(MAX_PLOT_STYLE_TABLES);
    Some(tables)
}

/// Annotative scaling stored in the `CADCRAFT_ANNOTATION` XRECORD: the current annotation scale
/// (CANNOSCALE), ANNOALLVISIBLE, the annotative blocks and the scales each annotative object
/// supports, by handle. The DXF Reference doesn't document how objects refer to their scales,
/// so this is CADCraft's own record; the scale list itself is the standard `ACAD_SCALELIST`.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct AnnoPayload {
    version: u32,
    #[serde(default)]
    cannoscale: Option<String>,
    #[serde(default)]
    annoallvisible: Option<i64>,
    #[serde(default)]
    blocks: Vec<String>,
    #[serde(default)]
    objects: Vec<AnnoObject>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub shared: crate::dxf_anno::SharedPlaces,
}

#[derive(Serialize, Deserialize)]
struct AnnoObject {
    handle: String,
    scales: Vec<cadcraft_doc::AnnoScale>,
    /// Where the object sits at a scale when it was moved there alone (see `Common::anno_moves`):
    /// a format without annotation scale contexts keeps them here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    moves: Vec<cadcraft_doc::AnnoMove>,
}

/// Most annotative objects read from one file.
const MAX_ANNO_OBJECTS: usize = 1_000_000;

/// JSON chunks for the annotative scaling XRECORD, or `None` when nothing differs from a new
/// drawing (1:1, ANNOALLVISIBLE 1, no annotative objects or blocks). The objects written with
/// AutoCAD's annotation scale contexts (`contexts`, see `dxf_anno`) are left to them.
pub(crate) fn anno_chunks(d: &cadcraft_doc::Drawing, contexts: impl Fn(&cadcraft_doc::Entity) -> bool) -> Option<Vec<String>> {
    let cannoscale = d.header.str("CANNOSCALE", "1:1");
    let annoallvisible = d.header.i64("ANNOALLVISIBLE", 1);
    let blocks: Vec<String> = d.blocks.values().filter(|b| b.annotative).map(|b| b.name.clone()).collect();
    let objects: Vec<AnnoObject> = d
        .model
        .iter()
        .chain(d.layouts.iter().flat_map(|l| l.entities.iter()))
        .filter(|e| cadcraft_doc::is_annotative(e) && !contexts(e))
        .map(|e| AnnoObject { handle: e.handle.hex(), scales: e.common.anno_scales.clone(), moves: e.common.anno_moves.clone() })
        .collect();
    // Native contexts describe existing scales only. A moved default would otherwise
    // become the starting position for a scale added after reopening.
    let shared: crate::dxf_anno::SharedPlaces = d
        .model
        .iter()
        .chain(d.layouts.iter().flat_map(|l| l.entities.iter()))
        .filter(|e| !e.common.anno_moves.is_empty() && contexts(e))
        .filter_map(|e| Some((e.handle.hex(), crate::dxf_anno::shared_place(d, e)?)))
        .collect();
    if cannoscale == "1:1" && annoallvisible == 1 && blocks.is_empty() && objects.is_empty() && shared.is_empty() {
        return None;
    }
    let p = AnnoPayload { version: 1, cannoscale: Some(cannoscale), annoallvisible: Some(annoallvisible), blocks, objects, shared };
    Some(json_chunks(&serde_json::to_string(&p).ok()?))
}

/// Parse the annotative scaling XRECORD text; `None` when it is not a payload we understand.
pub(crate) fn parse_anno(text: &str) -> Option<AnnoPayload> {
    if text.len() > MAX_PAYLOAD {
        return None;
    }
    let p: AnnoPayload = serde_json::from_str(text).ok()?;
    (p.version == 1 && p.objects.len() <= MAX_ANNO_OBJECTS && p.shared.len() <= MAX_ANNO_OBJECTS && p.blocks.len() <= MAX_ANNO_OBJECTS).then_some(p)
}

/// Apply a parsed annotative scaling record: variables, annotative blocks and each object's
/// scales (invalid scales and objects that can't be annotative are skipped).
pub(crate) fn apply_anno(d: &mut cadcraft_doc::Drawing, p: AnnoPayload) {
    if let Some(c) = p.cannoscale.filter(|c| !c.trim().is_empty() && c.len() <= 255) {
        d.header.set_str("CANNOSCALE", &c);
    }
    if let Some(v) = p.annoallvisible {
        d.header.set_i64("ANNOALLVISIBLE", i64::from(v != 0));
    }
    // Block names compare case-insensitively; one map keeps a long hostile list linear.
    let by_upper: std::collections::HashMap<String, String> = d.blocks.keys().map(|k| (k.to_ascii_uppercase(), k.clone())).collect();
    for name in &p.blocks {
        let key = by_upper.get(&name.to_ascii_uppercase()).cloned();
        if let Some(b) = key.and_then(|k| d.blocks.get_mut(&k)) {
            std::sync::Arc::make_mut(b).annotative = true;
        }
    }
    // Which layout holds each paper space object, found once: `modify_entity` searches every
    // layout for a handle model space lacks, which a long list of missing handles made quadratic.
    let mut in_layout: std::collections::HashMap<Handle, usize> = Default::default();
    if !p.objects.is_empty() {
        // First layout wins, as `modify_entity` did.
        for (i, l) in d.layouts.iter().enumerate() {
            for h in l.entities.handles() {
                in_layout.entry(h).or_insert(i);
            }
        }
    }
    for o in p.objects {
        let Some(h) = Handle::parse_hex(&o.handle) else { continue };
        let store = if d.model.contains(h) {
            &mut d.model
        } else if let Some(l) = in_layout.get(&h).and_then(|&i| d.layouts.get_mut(i)) {
            &mut l.entities
        } else {
            continue;
        };
        let mut scales: Vec<cadcraft_doc::AnnoScale> = Vec::new();
        for s in o.scales.into_iter().filter(|s| s.is_valid() && !s.name.trim().is_empty()) {
            if scales.len() < cadcraft_doc::MAX_SCALES && !scales.iter().any(|x| x.name.eq_ignore_ascii_case(&s.name)) {
                scales.push(s);
            }
        }
        // Each move once, for a scale the object keeps, by a finite offset.
        let mut moves: Vec<cadcraft_doc::AnnoMove> = Vec::new();
        for m in o.moves.into_iter().take(cadcraft_doc::MAX_SCALES) {
            let known = scales.iter().any(|s| s.name.eq_ignore_ascii_case(&m.scale));
            if known && m.by.is_finite() && !moves.iter().any(|x| x.scale.eq_ignore_ascii_case(&m.scale)) {
                moves.push(m);
            }
        }
        store.modify(h, |e| {
            if cadcraft_doc::can_be_annotative(&e.kind) {
                e.common.anno_scales = scales;
                e.common.anno_moves = moves;
            }
        });
    }
}

/// A SCALE object (DXF Reference, OBJECTS section): name (300), paper units (140), drawing
/// units (141); `None` when unusable.
pub(crate) fn read_scale(tags: &[Tag]) -> Option<cadcraft_doc::AnnoScale> {
    let name = tags.iter().find(|t| t.code == 300).map(Tag::str)?;
    let num = |c: i32| tags.iter().find(|t| t.code == c).map(Tag::f64);
    let s = cadcraft_doc::AnnoScale::new(name.trim(), num(140)?, num(141)?);
    (s.is_valid() && !s.name.is_empty() && s.name.len() <= 255).then_some(s)
}

/// Parse the constraint XRECORD text; `None` when it is not a payload we understand.
pub(crate) fn parse_constraints(text: &str) -> Option<(Vec<Constraint>, Parametric)> {
    if text.len() > MAX_PAYLOAD {
        return None;
    }
    let p: Payload = serde_json::from_str(text).ok()?;
    if p.version != 1 || p.constraints.len() > MAX_CONSTRAINTS {
        return None;
    }
    Some((p.constraints, p.parametric))
}

/// A view centre as a file stores it (VIEWPORT and VPORT group 12, VIEW group 10), as the
/// drawing point at the middle of the view. The stored centre is in display coordinates: their
/// origin is the view's `target` (VIEWPORT and VPORT group 17, VIEW group 12) and their axes are
/// turned by the view's `twist` (radians). Turning back keeps a twisted view on its part of the
/// drawing however far that is from the origin; a non-finite result keeps the stored centre.
pub(crate) fn dcs_center_to_model(c: cadcraft_geom::Vec2, twist: f64, target: cadcraft_geom::Vec2) -> cadcraft_geom::Vec2 {
    let m = c.rotate(-twist) + if target.is_finite() { target } else { cadcraft_geom::Vec2::ZERO };
    if m.is_finite() { m } else { c }
}

/// The display-coordinate view centre a file stores for the drawing point `m` at the middle of
/// a view with `twist`, its target at the origin (the inverse of [`dcs_center_to_model`]).
pub(crate) fn model_center_to_dcs(m: cadcraft_geom::Vec2, twist: f64) -> cadcraft_geom::Vec2 {
    let c = m.rotate(twist);
    if c.is_finite() { c } else { m }
}

/// [`dcs_center_to_model`] for a view from below, direction (0,0,-1): its display x axis runs
/// along -X of the drawing. Turning by the twist and then mirroring is mirroring and then
/// turning the other way.
pub(crate) fn below_center_to_model(c: cadcraft_geom::Vec2, twist: f64, target: cadcraft_geom::Vec2) -> cadcraft_geom::Vec2 {
    dcs_center_to_model(cadcraft_geom::Vec2::new(-c.x, c.y), -twist, target)
}

/// [`model_center_to_dcs`] for a view from below (the inverse of [`below_center_to_model`]).
pub(crate) fn model_center_to_below(m: cadcraft_geom::Vec2, twist: f64) -> cadcraft_geom::Vec2 {
    let c = model_center_to_dcs(m, -twist);
    cadcraft_geom::Vec2::new(-c.x, c.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_dimvar_has_a_code() {
        for (_, field) in cadcraft_doc::DIMVARS {
            assert!(dim_code(field).is_some(), "{field} has no DXF group code");
        }
    }

    /// 286/288 at the wire level: non-default values encode to the literal DXF
    /// group codes and decode back, so a renumbered mapping cannot pass.
    #[test]
    fn dimvars_286_and_288_encode_to_literal_codes() {
        let (code, kind) = dim_code("altTolZeroTight").unwrap();
        assert_eq!(code, 286);
        assert_eq!(encode(kind, &serde_json::json!(8), &|_| None, &|_| None, &|_| None), Some(DimVal::Int(8)));
        assert_eq!(dim_field(286).map(|(f, _)| f), Some("altTolZeroTight"));
        assert_eq!(canonical("altTolZeroTight", &serde_json::json!(8)), Some(serde_json::json!(8)));
        let (code, kind) = dim_code("userPositionedText").unwrap();
        assert_eq!(code, 288);
        assert_eq!(encode(kind, &serde_json::json!(true), &|_| None, &|_| None, &|_| None), Some(DimVal::Int(1)));
        assert_eq!(dim_field(288).map(|(f, _)| f), Some("userPositionedText"));
        assert_eq!(canonical("userPositionedText", &serde_json::json!(true)), Some(serde_json::json!(true)));
    }

    #[test]
    fn arrow_names() {
        assert_eq!(arrow_block_name("_DOT").map(|x| x.0).as_deref(), Some("_DOT"));
        assert_eq!(arrow_block_name("Architectural tick").map(|x| x.0).as_deref(), Some("_ArchTick"));
        assert!(arrow_block_name("").is_none());
        assert!(arrow_block_name("nonsense").is_none());
        assert!(is_standard_arrow("_dot"));
    }

    /// A named UCS with very short axes is matched by its own axes only, not by the same short
    /// axes turned another way; unit axes still match to rounding.
    #[test]
    fn named_frame_axes_match_relative_to_their_length() {
        use cadcraft_geom::Vec3;
        let ucs = |x: Vec3, y: Vec3| cadcraft_doc::Ucs { name: "A".into(), origin: Vec3::ZERO, x_axis: x, y_axis: y };
        let tiny = ucs(Vec3::new(1e-10, 0.0, 0.0), Vec3::new(0.0, 1e-10, 0.0));
        assert!(is_named_frame(&tiny, Vec3::ZERO, tiny.x_axis, tiny.y_axis));
        assert!(!is_named_frame(&tiny, Vec3::ZERO, Vec3::new(0.0, 1e-10, 0.0), Vec3::new(-1e-10, 0.0, 0.0)));
        let unit = ucs(Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        assert!(is_named_frame(&unit, Vec3::ZERO, Vec3::new(1.0, 1e-12, 0.0), Vec3::new(-1e-12, 1.0, 0.0)));
        assert!(!is_named_frame(&unit, Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)));
    }

    /// An xdata run from (code, value) pairs.
    fn run(list: &[(i32, &str)]) -> Vec<Tag> {
        list.iter().map(|(code, value)| Tag::s(*code, *value)).collect()
    }

    /// `x` without its DSTYLE lists.
    fn without_dstyle(mut x: Vec<Tag>) -> Vec<Tag> {
        remove_xdata_lists(&mut x, DSTYLE_LIST);
        x
    }

    /// Whether a run still holds a list [`xdata_list`] would read: a DSTYLE name group followed
    /// by an opening brace.
    fn has_dstyle_list(x: &[Tag]) -> bool {
        x.windows(2).any(|w| matches!(w, [a, b] if a.code == 1000 && a.str() == DSTYLE_LIST && b.code == 1002 && b.str() == "{"))
    }

    /// A string that only has a list's name starts no list: the list after it is still read,
    /// and removing the lists takes that list and leaves the string.
    #[test]
    fn a_loose_name_string_does_not_hide_the_list_after_it() {
        let list = [(1000, "DSTYLE"), (1002, "{"), (1070, "41"), (1040, "1.5"), (1002, "}")];
        for before in [vec![(1000, "DSTYLE"), (1070, "7")], vec![(1000, "DSTYLE")]] {
            let mut x = run(&before);
            x.extend(run(&list));
            x.push(Tag::s(1000, "TAIL"));
            assert_eq!(xdata_list(&x, DSTYLE_LIST), run(&[(1070, "41"), (1040, "1.5")]), "{before:?}");
            let mut want = run(&before);
            want.push(Tag::s(1000, "TAIL"));
            assert_eq!(without_dstyle(x), want, "{before:?}");
        }
        // A name string with no list anywhere is no list and stays.
        let loose = run(&[(1000, "DSTYLE"), (1070, "7")]);
        assert!(xdata_list(&loose, DSTYLE_LIST).is_empty());
        assert_eq!(without_dstyle(loose.clone()), loose);
    }

    /// Removing takes each list whole: its nested braces with it, and a list left open to the
    /// end of the run.
    #[test]
    fn removing_lists_takes_nested_braces_and_an_unclosed_list() {
        let nested = [(1000, "DSTYLE"), (1002, "{"), (1002, "{"), (1070, "1"), (1002, "}"), (1070, "2")];
        let mut closed = run(&[(1000, "A")]);
        closed.extend(run(&nested));
        closed.extend(run(&[(1002, "}"), (1000, "B")]));
        assert_eq!(xdata_list(&closed, DSTYLE_LIST), run(&nested[2..]));
        assert_eq!(without_dstyle(closed), run(&[(1000, "A"), (1000, "B")]));
        let mut open = run(&[(1000, "A")]);
        open.extend(run(&nested));
        assert_eq!(xdata_list(&open, DSTYLE_LIST), run(&nested[2..]));
        assert_eq!(without_dstyle(open), run(&[(1000, "A")]));
    }

    /// The groups of `x`, each with how many braces are open around it, in a fixed order: for
    /// comparing what two runs hold and how deep, whatever their order.
    fn sorted(x: &[Tag]) -> Vec<(i32, String, usize)> {
        let mut depth = 0usize;
        let mut out = Vec::with_capacity(x.len());
        for t in x {
            if t.code == 1002 && t.str() == "}" {
                depth = depth.saturating_sub(1);
            }
            out.push((t.code, t.str(), depth));
            if t.code == 1002 && t.str() == "{" {
                depth += 1;
            }
        }
        out.sort();
        out
    }

    /// Removing takes the lists of the run as given and nothing else. Where a removed list stood
    /// between a name string and an opening brace, the groups in those braces are no list's and
    /// stay; every group kept is as deep in braces as it was; what is left still holds no list,
    /// and removing again changes nothing (a file written from it reads the same).
    #[test]
    fn removing_lists_keeps_the_groups_that_become_adjacent() {
        let list = [(1000, "DSTYLE"), (1002, "{"), (1070, "41"), (1040, "1.5"), (1002, "}")];
        let group = [(1002, "{"), (1000, "KEEP"), (1002, "}")];
        let loose = (1000, "DSTYLE");
        let (open, close) = ((1002, "{"), (1002, "}"));
        // Each case: the run, and how many groups its lists take.
        let cases: Vec<(Vec<(i32, &str)>, usize)> = vec![
            // One loose name string before the list, an unnamed group after it.
            ([&[loose][..], &list, &group, &[(1000, "B")]].concat(), list.len()),
            // Two loose strings, in lower case too (names are read in any case).
            ([&[(1000, "dstyle"), loose][..], &list, &group].concat(), list.len()),
            // Two lists, one after the other, between the string and the group.
            ([&[(1000, "A"), loose][..], &list, &list, &group, &group].concat(), 2 * list.len()),
            // A list after the group as well: the string must not land in front of it.
            ([&[loose][..], &list, &group, &list, &group].concat(), 2 * list.len()),
            // The string right before a group in the run as given is that list's name.
            ([&[(1000, "A")][..], &[loose], &group, &list, &group].concat(), 1 + group.len() + list.len()),
            // All of it inside an outer group: the string must stay inside that group.
            ([&[open, loose][..], &list, &group, &[close, (1000, "B")]].concat(), list.len()),
            // Two deep, with a second group after the first and one more string outside.
            ([&[open, open, loose][..], &list, &group, &group, &[close, close, loose]].concat(), list.len()),
            // Strings held at three depths at once, each released inside its own group.
            ([&[loose, loose, open, close, open].repeat(3)[..], &group, &[(1000, "B"), close, close, close]].concat(), 9),
            // An outer group that is never closed.
            ([&[open, (1000, "A"), loose][..], &list, &list, &group].concat(), 2 * list.len()),
        ];
        for (case, removed) in cases {
            let x = run(&case);
            let left = without_dstyle(x.clone());
            assert!(!has_dstyle_list(&left) && xdata_list(&left, DSTYLE_LIST).is_empty(), "{case:?}: {left:?}");
            assert_eq!(left.len(), x.len() - removed, "{case:?}: only the lists' groups went: {left:?}");
            assert!(left.windows(3).any(|w| w == run(&group)), "{case:?}: the unnamed group is whole: {left:?}");
            let mut before = sorted(&x);
            for g in sorted(&left) {
                let at = before.iter().position(|b| *b == g);
                assert!(at.is_some(), "{case:?}: {g:?} is new, or not as deep in braces as it was: {left:?}");
                before.remove(at.unwrap_or_default());
            }
            assert_eq!(without_dstyle(left.clone()), left, "{case:?}: removing again changes nothing");
        }
        // The first case, group by group: the loose string is behind the braces it stood before.
        let left = without_dstyle(run(&[&[loose][..], &list, &group, &[(1000, "B")]].concat()));
        assert_eq!(left, run(&[(1002, "{"), (1000, "KEEP"), (1002, "}"), (1000, "DSTYLE"), (1000, "B")]));
        // Inside an outer group it stays inside it, before the brace that closes that group.
        let left = without_dstyle(run(&[&[open, loose][..], &list, &group, &[close, (1000, "B")]].concat()));
        assert_eq!(left, run(&[open, open, (1000, "KEEP"), close, loose, close, (1000, "B")]));
    }

    /// Many lists one after another are all removed and the groups around and between them stay
    /// in order (one pass over the run: the count here is far past what one object may hold).
    #[test]
    fn many_consecutive_lists_are_removed() {
        const LISTS: usize = 60_000;
        let mut x = run(&[(1000, "HEAD")]);
        for i in 0..LISTS {
            x.extend(run(&[(1000, "DSTYLE"), (1002, "{"), (1070, "41"), (1002, "}")]));
            if i % 20_000 == 0 {
                x.push(Tag::s(1070, i.to_string()));
            }
        }
        x.push(Tag::s(1000, "TAIL"));
        assert_eq!(without_dstyle(x), run(&[(1000, "HEAD"), (1070, "0"), (1070, "20000"), (1070, "40000"), (1000, "TAIL")]));
    }

    /// The canonical value of a dimension variable is the same whether it is worked out, taken as
    /// it is (a real field), or remembered: for every field, numbers of every kind (negative,
    /// zero, whole, huge, out of range) and text, twice over.
    #[test]
    fn canonical_matches_working_it_out() {
        let defaults = serde_json::to_value(DimStyle::default()).unwrap();
        let fields: Vec<&'static str> = defaults.as_object().unwrap().keys().filter_map(|k| DimStyle::field_name(k)).collect();
        assert!(fields.iter().any(|f| real_field(f)) && fields.iter().any(|f| !real_field(f)));
        let values = [
            serde_json::json!(0),
            serde_json::json!(1),
            serde_json::json!(-1),
            serde_json::json!(2.5),
            serde_json::json!(-0.25),
            serde_json::json!(999.9999999999856),
            serde_json::json!(256),
            serde_json::json!(1e300),
            serde_json::json!(u64::MAX),
            serde_json::json!("3.5"),
            serde_json::json!("abc"),
            serde_json::json!(true),
            Value::Null,
        ];
        for _ in 0..2 {
            for field in &fields {
                for v in &values {
                    assert_eq!(canonical(field, v), canonical_uncached(field, v), "{field} = {v}");
                }
            }
        }
    }

    use cadcraft_doc::PlotStyle;

    fn named(name: &str) -> PlotStyleTable {
        let styles = (0..40).map(|i| PlotStyle { name: format!("Pen {i}"), description: "d".repeat(100), ..PlotStyle::default() }).collect();
        PlotStyleTable::named(name, "", styles)
    }

    fn text_of(records: &[Vec<String>]) -> impl FnMut(&str) -> Option<String> + '_ {
        move |key| (1..=records.len()).find(|n| plot_styles_key(*n) == key).map(|n| records[n - 1].concat())
    }

    /// What a build that knows neither version 2 nor the further records reads: the first record,
    /// when it is version 1.
    fn read_by_version_1(records: &[Vec<String>]) -> Option<Vec<PlotStyleTable>> {
        let p: PlotStylesPayload = serde_json::from_str(&records.first()?.concat()).ok()?;
        (p.version == 1).then_some(p.tables)
    }

    fn exact(name: &str) -> PlotStyleTable {
        let mut table = PlotStyleTable::color_dependent(name, "", |_| None);
        table.styles.push(PlotStyle { name: "#3478B6".into(), ..PlotStyle::default() });
        table
    }

    #[test]
    fn tables_are_marked_for_the_readers_that_know_them() {
        let mut indexed = PlotStyleTable::builtin(cadcraft_doc::MONOCHROME_CTB).unwrap();
        let records = plot_style_records(std::slice::from_ref(&indexed));
        assert!(records[0].concat().starts_with("{\"version\":1,"));
        indexed.styles.push(PlotStyle { name: "#3478B6".into(), ..PlotStyle::default() });
        let records = plot_style_records(std::slice::from_ref(&indexed));
        assert!(records[0].concat().starts_with("{\"version\":2,"));
        assert_eq!(read_plot_style_records(text_of(&records)).unwrap(), vec![indexed]);
        assert!(plot_style_records(&[]).is_empty());
    }

    #[test]
    fn a_table_with_exact_colours_does_not_hide_the_others_from_a_version_1_reader() {
        let (a, b) = (named("a.stb"), named("b.stb"));
        let records = plot_style_records(&[a.clone(), exact("x.ctb"), b.clone(), exact("y.ctb")]);
        assert_eq!(read_by_version_1(&records), Some(vec![a.clone(), b.clone()]));
        // Ours reads them all, the exact ones last, and saves them the same way again.
        let read = read_plot_style_records(text_of(&records)).unwrap();
        assert_eq!(read, [a, b, exact("x.ctb"), exact("y.ctb")]);
        assert_eq!(plot_style_records(&read), records);
    }

    #[test]
    fn the_first_tables_up_to_the_readers_limit_are_the_ones_kept() {
        let mut tables = vec![exact("x.ctb")];
        tables.extend((0..MAX_PLOT_STYLE_TABLES).map(|i| named(&format!("t{i}.stb"))));
        let records = plot_style_records(&tables);
        let read = read_plot_style_records(text_of(&records)).unwrap();
        // The exact one is written last, but it is among the first 1,000 of the drawing.
        assert_eq!(read.len(), MAX_PLOT_STYLE_TABLES);
        assert_eq!(read.last(), Some(&tables[0]));
        assert_eq!(read[..MAX_PLOT_STYLE_TABLES - 1], tables[1..MAX_PLOT_STYLE_TABLES]);
        assert_eq!(plot_style_records(&read), records);
    }

    #[test]
    fn tables_the_reader_drops_take_no_place_among_the_first_ones() {
        // A table without a name is dropped by the reader, and one too big for a record is left
        // out, so neither uses up one of the places.
        let mut tables = vec![named(" "), named("")];
        tables.extend((0..MAX_PLOT_STYLE_TABLES).map(|i| named(&format!("t{i}.stb"))));
        let usable = tables[2..].to_vec();
        let read = read_plot_style_records(text_of(&plot_style_records(&tables))).unwrap();
        assert_eq!(read, usable);
        // One more than the limit: the last of the usable ones is left out.
        tables.push(named("last.stb"));
        let read = read_plot_style_records(text_of(&plot_style_records(&tables))).unwrap();
        assert_eq!(read, usable);
        let one = serde_json::to_string(&usable[0]).unwrap().len();
        let mut big = named("big.stb");
        big.description = "d".repeat(one);
        let records = plot_style_records_within(&[big, usable[0].clone()], 2 * one);
        assert_eq!(read_plot_style_records(text_of(&records)).unwrap(), usable[..1]);
    }

    #[test]
    fn a_version_2_record_with_both_kinds_of_table_still_reads() {
        let tables = [exact("x.ctb"), named("a.stb")];
        let text = serde_json::json!({"version": 2, "tables": tables}).to_string();
        assert_eq!(read_plot_style_records(text_of(&[vec![text]])).unwrap(), tables);
    }

    #[test]
    fn tables_over_a_records_budget_go_on_in_the_next_record() {
        let tables: Vec<_> = (0..6).map(|i| named(&format!("t{i}.stb"))).collect();
        let one = serde_json::to_string(&tables[0]).unwrap().len();
        // Room for two tables (and the frame) per record.
        let budget = 2 * one + 100;
        let records = plot_style_records_within(&tables, budget);
        assert!(records.len() > 1);
        for record in &records {
            let text = record.concat();
            assert!(text.len() <= budget, "{} > {budget}", text.len());
        }
        assert_eq!(read_plot_style_records(text_of(&records)).unwrap(), tables);
        // A build that reads only the first record keeps the tables in it.
        assert_eq!(read_by_version_1(&records).unwrap(), tables[..2]);
        // A table that alone is over the budget is left out; the others are kept.
        let kept = plot_style_records_within(&tables[..1], one / 2);
        assert!(kept.is_empty());
    }

    #[test]
    fn a_later_record_that_is_not_understood_leaves_the_first_alone() {
        let tables: Vec<_> = (0..4).map(|i| named(&format!("t{i}.stb"))).collect();
        let one = serde_json::to_string(&tables[0]).unwrap().len();
        let mut records = plot_style_records_within(&tables, 2 * one + 100);
        records[1] = vec!["not json".into()];
        let read = read_plot_style_records(text_of(&records)).unwrap();
        assert_eq!(read, tables[..2]);
        assert!(read_plot_style_records(|_| None).is_none());
    }
}
