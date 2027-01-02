use std::collections::HashMap;

use super::{DimVal, Drawing, HVal, K, Ucs, Vec3, Version, W, dxf_ext};

/// Header variables we write, with their group codes (DXF Reference, HEADER section).
/// `P2`/`P3` = 2D/3D point.
const HEADER_VARS: &[(&str, i32)] = &[
    ("INSBASE", -3),
    ("LIMMIN", -2),
    ("LIMMAX", -2),
    ("SNAPUNIT", -2),
    ("GRIDUNIT", -2),
    ("TILEMODE", 70),
    ("ORTHOMODE", 70),
    ("FILLMODE", 70),
    ("MIRRTEXT", 70),
    ("LTSCALE", 40),
    ("ATTMODE", 70),
    ("TEXTSIZE", 40),
    ("TRACEWID", 40),
    ("CMLSTYLE", 2),
    ("CMLJUST", 70),
    ("CMLSCALE", 40),
    ("TEXTSTYLE", 7),
    ("CTABLESTYLE", 7),
    ("CLAYER", 8),
    ("CELTYPE", 6),
    ("CECOLOR", 62),
    ("CELTSCALE", 40),
    ("DIMSCALE", 40),
    ("DIMSTYLE", 2),
    ("DIMASSOC", 280),
    ("LUNITS", 70),
    ("LUPREC", 70),
    ("AUNITS", 70),
    ("AUPREC", 70),
    ("ELEVATION", 40),
    ("THICKNESS", 40),
    ("FILLETRAD", 40),
    ("CHAMFERA", 40),
    ("CHAMFERB", 40),
    ("CHAMFERC", 40),
    ("CHAMFERD", 40),
    ("ANGBASE", 50),
    ("ANGDIR", 70),
    // Model space's current UCS (each layout's is in its LAYOUT object).
    ("UCSNAME", 2),
    ("UCSORG", -3),
    ("UCSXDIR", -3),
    ("UCSYDIR", -3),
    ("PDMODE", 70),
    ("PDSIZE", 40),
    ("PLINEWID", 40),
    ("SPLINESEGS", 70),
    ("CELWEIGHT", 370),
    ("LWDISPLAY", 290),
    ("PSTYLEMODE", 290),
    ("INSUNITS", 70),
    ("MEASUREMENT", 70),
    ("REGENMODE", 70),
    ("PSLTSCALE", 70),
    // The model view the drawing is saved at, as DXF keeps it in HEADER (the `*ACTIVE` VPORT
    // record below repeats it). Written so a drawing opened on its saved view saves it back.
    ("VIEWCTR", -2),
    ("VIEWSIZE", 40),
    // The drawing's "last saved by" property, kept as read: the DWG bridge stores it in the
    // DWG's summary info, which was left empty.
    ("LASTSAVEDBY", 1),
    // Where the relative hyperlinks of the drawing start, kept as read.
    ("HYPERLINKBASE", 1),
];

/// Model space's current UCS from the header (UCSORG, UCSXDIR, UCSYDIR, UCSNAME): unusable
/// values are the World UCS's, so a broken one read from a file isn't written back.
pub(super) fn model_ucs(d: &Drawing) -> Ucs {
    let h = &d.header;
    let p = |name: &str| h.point(name).filter(|v| v.is_finite());
    let axis = |name: &str| p(name).filter(|v| v.len() > 1e-12);
    let (x, y, usable) = match (axis("UCSXDIR"), axis("UCSYDIR")) {
        (Some(x), Some(y)) if x.cross(y).len() > 1e-9 * x.len() * y.len() => (x, y, true),
        _ => (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), false),
    };
    // The name only of a UCS table record whose frame the current UCS still is: a name read from
    // a file without its record, beside axes replaced by the World UCS's, or beside an origin or
    // axes of its own (restoring the name would move the UCS) is dropped.
    let origin = p("UCSORG").unwrap_or(Vec3::ZERO);
    let raw = h.str("UCSNAME", "");
    let name = crate::dxf_ext::named_ucs(&d.ucss, &raw, origin, x, y).filter(|_| usable).map(|u| u.name.clone()).unwrap_or_default();
    Ucs { name, origin, x_axis: x, y_axis: y }
}

/// The current dimension style's variables as header variables (`$DIMTXT`, `$DIMDEC`…), after
/// `$DIMSTYLE`: AutoCAD draws new and updated dimensions with the header's DIM* values, which
/// otherwise stay its defaults (0.18 text, 4 decimals) whatever the current style says (#1051).
/// `$DIMSCALE` is a header variable of its own. Variables set with SETVAR that differ from the
/// style are its overrides and are written instead, so they are kept with the drawing (#3100).
/// An arrowhead is named as its block is in the file (`arrows`, by exact name, else by upper-case
/// name), so that the name leads to the block: "Architectural tick" is `_ArchTick` there.
fn dim_header_vars(w: &mut W, d: &Drawing, arrows: &HashMap<String, String>) {
    let name = d.header.str("DIMSTYLE", "Standard");
    let Some(style) = d.dim_style(&name) else { return };
    let mut v = serde_json::to_value(style).unwrap_or_default();
    if let Some(fields) = v.as_object_mut() {
        fields.extend(d.dim_overrides());
    }
    let none = |_: &str| None;
    for (var, field) in cadcraft_doc::DIMVARS {
        if *var == "DIMSCALE" {
            continue;
        }
        let (Some(value), Some((_, _, kind))) = (v.get(*field), dxf_ext::DIM_CODES.iter().find(|(f, _, _)| f == field)) else { continue };
        match kind {
            // Names, not handles, in the header.
            K::TextStyle | K::Block => {
                let Some(n) = value.as_str() else { continue };
                if *kind == K::TextStyle && n.trim().is_empty() {
                    continue;
                }
                w.s(9, format!("${var}"));
                if *kind == K::TextStyle {
                    w.s(7, n);
                } else {
                    let written = arrows.get(n.trim()).or_else(|| arrows.get(&n.trim().to_ascii_uppercase()));
                    w.s(1, written.map_or(n, String::as_str));
                }
            }
            K::Linetype => {}
            _ => match dxf_ext::encode(*kind, value, &none, &none, &none) {
                Some(DimVal::Real(x)) => {
                    w.s(9, format!("${var}"));
                    w.f(40, x);
                }
                Some(DimVal::Angle(deg)) => {
                    w.s(9, format!("${var}"));
                    w.f(40, deg.to_radians());
                }
                Some(DimVal::Int(i)) if i16::try_from(i).is_ok() => {
                    w.s(9, format!("${var}"));
                    w.i(70, i);
                }
                Some(DimVal::Str(t)) => {
                    w.s(9, format!("${var}"));
                    w.s(1, t);
                }
                _ => {}
            },
        }
    }
}

/// `$XCLIPFRAME`: whether clipped references show their boundary (0 no, 1 yes, 2 yes but not
/// plotted). Left out, CADCraft takes its default, 2. From 2010 on it is a 280 with these
/// values; 2004 and 2007 have a 290, yes or no, so there 2 is left out: written as 1 it would come
/// back plotted. No 2000 file is known to hold it, so a DXF of that version goes without; the DWG
/// bridge is R2000 text whatever the DWG's version, and its reader takes the 280.
fn clip_frame_var(w: &mut W, d: &Drawing, version: Version, bridge: bool) {
    let Some(mode) = d.header.get("XCLIPFRAME").and_then(HVal::as_i64) else { return };
    let (code, value) = match version {
        _ if bridge || version >= Version::R2010 => (280, mode),
        Version::R2004 | Version::R2007 if matches!(mode, 0 | 1) => (290, mode),
        _ => return,
    };
    w.s(9, "$XCLIPFRAME");
    w.i(code, value);
}

/// Write modelled HEADER variables with their declared DXF group types, then dimension style variables.
/// `bridge`: the text is for the DWG bridge, not a DXF file.
pub(super) fn header_vars(w: &mut W, d: &Drawing, version: Version, bridge: bool, arrows: &HashMap<String, String>) {
    for (name, code) in HEADER_VARS {
        // Not a HEADER variable of a DXF file: it goes in the variable dictionary (#3972). The DWG
        // writer takes it from this text.
        if *name == "CTABLESTYLE" && !bridge {
            continue;
        }
        let Some(v) = d.header.get(name) else { continue };
        match (*code, v) {
            (-2 | -3, HVal::Point(p)) => {
                let p = match *name {
                    "SNAPUNIT" => d.header.snap_unit().to3(0.0),
                    "GRIDUNIT" => d.header.grid_unit().to3(0.0),
                    "UCSORG" => model_ucs(d).origin,
                    "UCSXDIR" => model_ucs(d).x_axis,
                    "UCSYDIR" => model_ucs(d).y_axis,
                    _ => *p,
                };
                w.s(9, format!("${name}"));
                w.f(10, p.x);
                w.f(20, p.y);
                if *code == -3 {
                    w.f(30, p.z);
                }
            }
            (-2 | -3, _) => {}
            (c @ (40 | 50), v) => {
                if let Some(f) = v.as_f64() {
                    // ANGBASE is held in radians; `$ANGBASE` (group 50) is in degrees, while
                    // `$CHAMFERD` (group 40) is in radians.
                    let f = if *name == "ANGBASE" { f.to_degrees() } else { f };
                    w.s(9, format!("${name}"));
                    w.f(c, f);
                }
            }
            (c @ (62 | 70 | 280 | 290 | 370), v) => {
                if let Some(i) = v.as_i64() {
                    if *name == "SPLINESEGS" && i16::try_from(i).is_err() {
                        continue;
                    }
                    w.s(9, format!("${name}"));
                    w.i(c, i);
                }
            }
            // Only the name of a UCS the drawing has, with the axes written above.
            (c, _) if *name == "UCSNAME" => {
                w.s(9, "$UCSNAME");
                w.s(c, model_ucs(d).name);
            }
            (c, v) => {
                if let Some(t) = v.as_str() {
                    w.s(9, format!("${name}"));
                    w.s(c, t);
                }
            }
        }
    }
    clip_frame_var(w, d, version, bridge);
    dim_header_vars(w, d, arrows);
}

/// `$DWGCODEPAGE`: before 2007 the code page read from the file when CADCraft knows it, in which
/// a saved file's text is written (characters outside it as `\U+XXXX` escapes); otherwise, and
/// from 2007 (UTF-8 text), `ANSI_1252`.
pub(crate) fn code_page(d: &Drawing, version: Version) -> String {
    let read = d.header.get("DWGCODEPAGE").and_then(HVal::as_str).map(str::trim).unwrap_or_default();
    let known = read.is_ascii() && read.len() <= 32 && craft_dxf::decode_code_page(b"", read).is_some();
    if version < Version::R2007 && known { read.to_string() } else { "ANSI_1252".into() }
}
