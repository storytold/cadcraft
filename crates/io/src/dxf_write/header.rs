use super::{DimVal, Drawing, HVal, K, Ucs, Vec3, Version, W, dxf_ext};

/// Header variables we write, with their group codes (DXF Reference, HEADER section).
/// `P2`/`P3` = 2D/3D point.
const HEADER_VARS: &[(&str, i32)] = &[
    ("INSBASE", -3),
    ("LIMMIN", -2),
    ("LIMMAX", -2),
    ("SNAPUNIT", -2),
    ("GRIDUNIT", -2),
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
/// The variables it wrote, so the caller does not write a header copy of them again.
fn dim_header_vars(w: &mut W, d: &Drawing) -> Vec<&'static str> {
    let name = d.header.str("DIMSTYLE", "Standard");
    let Some(style) = d.dim_style(&name) else { return Vec::new() };
    let mut written = Vec::new();
    let mut v = serde_json::to_value(style).unwrap_or_default();
    if let Some(fields) = v.as_object_mut() {
        fields.extend(d.dim_overrides());
    }
    let none = |_: &str| None;
    for (var, field) in cadcraft_doc::DIMVARS {
        if *var == "DIMSCALE" {
            continue;
        }
        // A header `$DIMATFIT` the drawing itself carries wins over the style's fit: R14 files
        // hold a bit-coded `$DIMFIT` (5, say) that no style fit (0–3) can hold, and the merged
        // value below only ever sees the style's. Skipping the claim lets the generic write-back
        // emit the stored header value as read.
        if *var == "DIMATFIT" && d.header.get("DIMATFIT").is_some() {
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
                w.s(if *kind == K::TextStyle { 7 } else { 1 }, n);
                written.push(*var);
            }
            K::Linetype => {}
            _ => match dxf_ext::encode(*kind, value, &none, &none, &none) {
                Some(DimVal::Real(x)) => {
                    w.s(9, format!("${var}"));
                    w.f(40, x);
                    written.push(*var);
                }
                Some(DimVal::Int(i)) if i16::try_from(i).is_ok() => {
                    w.s(9, format!("${var}"));
                    w.i(70, i);
                    written.push(*var);
                }
                Some(DimVal::Str(t)) => {
                    w.s(9, format!("${var}"));
                    w.s(1, t);
                    written.push(*var);
                }
                _ => {}
            },
        }
    }
    written
}

/// Group codes of header variables the modelled list ([`HEADER_VARS`]) and the dimension
/// style variables do not write with their usual code (DXF Reference; the common codes are
/// 70 for integers, 40 for reals and 1 for strings, by [`header_code`]).
const HEADER_VAR_CODES: &[(&str, i32)] = &[
    ("ACADMAINTVER", 90),
    ("ANNOALLVISIBLE", 290),
    ("CAMERADISPLAY", 290),
    ("CANNOSCALE", 2),
    ("CSHADOW", 280),
    ("DGNFRAME", 280),
    ("DIMLTEX1", 6),
    ("DIMLTEX2", 6),
    ("DIMLTYPE", 6),
    ("DWFFRAME", 280),
    ("ENDCAPS", 280),
    ("EXTNAMES", 290),
    ("FINGERPRINTGUID", 2),
    ("HALOGAP", 280),
    ("HIDETEXT", 280),
    ("INDEXCTL", 280),
    ("INTERFERECOLOR", 62),
    ("INTERSECTIONDISPLAY", 280),
    ("JOINSTYLE", 280),
    ("LIGHTGLYPHDISPLAY", 280),
    ("LOFTNORMALS", 280),
    ("OBSLTYPE", 280),
    ("OLESTARTUP", 290),
    ("PUCSBASE", 2),
    ("PUCSNAME", 2),
    ("PUCSORTHOREF", 2),
    ("REALWORLDSCALE", 290),
    ("SHOWHIST", 280),
    ("SNAPANG", 50),
    ("SOLIDHIST", 280),
    ("SORTENTS", 280),
    ("TILEMODELIGHTSYNCH", 280),
    ("UCSBASE", 2),
    ("UCSORTHOREF", 2),
    ("VERSIONGUID", 2),
    ("XCLIPFRAME", 280),
    ("XEDIT", 290),
];

/// The group code a header variable that neither list above writes goes out with: its
/// declared code when known ([`HEADER_VAR_CODES`]), else by value kind (70/40/1, points 10).
fn header_code(name: &str, v: &HVal) -> i32 {
    if let Some((_, code)) = HEADER_VAR_CODES.iter().find(|(n, _)| *n == name) {
        return *code;
    }
    match v {
        HVal::Int(_) => 70,
        HVal::Real(_) => 40,
        HVal::Str(_) => 1,
        HVal::Point(_) => 10,
    }
}

/// Write modelled HEADER variables with their declared DXF group types, then the dimension
/// style variables, then every other variable the drawing holds, as read: a file's
/// unmodelled variables (`$OSMODE`, `$MAXACTVP`, `$LASTSAVEDBY`…) survive a save instead of
/// being dropped (~50 per DWG file in the round-trip report).
pub(super) fn header_vars(w: &mut W, d: &Drawing) {
    for (name, code) in HEADER_VARS {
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
                    // ANGBASE is held in radians; `$ANGBASE` is in degrees.
                    let f = if *name == "ANGBASE" { f.to_degrees() } else { f };
                    w.s(9, format!("${name}"));
                    w.f(c, f);
                }
            }
            (c @ (62 | 70 | 280 | 290 | 370), v) => {
                if let Some(i) = v.as_i64() {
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
    let dim_written = dim_header_vars(w, d);
    // Every other variable the drawing holds, as read. Written by the header section itself
    // or above: $ACADVER, $DWGCODEPAGE, $EXTMIN/$EXTMAX, $HANDSEED. $CMLEADERSTYLE is not a
    // HEADER variable: the current multileader style travels in its dictionary XRECORD.
    // $UCSICON likewise is not one: it is the *ACTIVE VPORT's group 74, written there.
    // $CANNOSCALE is not a DXF header variable either (AutoCAD warns "unknown header
    // variable" and ignores it); the current annotation scale travels in CADCraft's
    // annotation record and, in DWG, its dictionary variable.
    // CADCraft's own variables ($CADCRAFT_*, and $CECOLOR_RGB, a true colour's RGB twin) are
    // session state, not the file's — except `$CADCRAFT_SUMMARY`: the bridge DWG<->DXF carrier
    // for the DWG SummaryInfo (which DXF has no section for), written back as read so a cycle
    // through DXF keeps the drawing's custom properties. Other readers ignore it.
    let written: std::collections::HashSet<&str> = HEADER_VARS
        .iter()
        .map(|(name, _)| *name)
        .chain(dim_written)
        .chain(["ACADVER", "DWGCODEPAGE", "EXTMIN", "EXTMAX", "HANDSEED", "CMLEADERSTYLE", "CECOLOR_RGB", "UCSICON", "CANNOSCALE"])
        .collect();
    for (name, v) in &d.header.vars {
        if written.contains(name.as_str()) || (name.starts_with("CADCRAFT_") && name != "CADCRAFT_SUMMARY") {
            continue;
        }
        // Values with no DXF text form worth writing back: a non-finite real or point
        // component, and an integer a 16-bit (70) group cannot hold (other readers drop
        // those, as the dimension writer already assumes).
        match v {
            HVal::Real(r) if !r.is_finite() => continue,
            HVal::Point(p) if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) => continue,
            HVal::Int(i) if header_code(name, v) == 70 && i16::try_from(*i).is_err() => continue,
            _ => {}
        }
        let code = header_code(name, v);
        w.s(9, format!("${name}"));
        match v {
            HVal::Point(p) => {
                w.f(10, p.x);
                w.f(20, p.y);
                if p.z != 0.0 {
                    w.f(30, p.z);
                }
            }
            HVal::Int(i) => w.i(code, *i),
            HVal::Real(r) => w.f(code, *r),
            HVal::Str(s) => w.s(code, s),
        }
    }
}

/// `$DWGCODEPAGE`: before 2007 the code page read from the file when CADCraft knows it, in which
/// a saved file's text is written (characters outside it as `\U+XXXX` escapes); otherwise, and
/// from 2007 (UTF-8 text), `ANSI_1252`.
pub(crate) fn code_page(d: &Drawing, version: Version) -> String {
    let read = d.header.get("DWGCODEPAGE").and_then(HVal::as_str).map(str::trim).unwrap_or_default();
    let known = read.is_ascii() && read.len() <= 32 && craft_dxf::decode_code_page(b"", read).is_some();
    if version < Version::R2007 && known { read.to_string() } else { "ANSI_1252".into() }
}
