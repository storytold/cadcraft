use super::common::T;
use super::mtext_dxf::decode_contents;
use super::objects::MAX_OBJECTS;
use super::{
    BlockProps, Color, DashElement, DimStyle, Drawing, HVal, HashMap, Layer, Linetype, Lineweight, NamedView, Rgb, Rx, Tag, TextStyle, Ucs, Vec2,
    Vec3, VportConfig, VportTile, record_slices,
};
use crate::dxf_ext::ByName;
use cadcraft_doc::View3d;
use cadcraft_fonts::windows::windows_font;
use craft_dxf::lin_pat::MAX_LINETYPE_ELEMENTS;

pub(super) fn header(tags: &[Tag], d: &mut Drawing) {
    let mut i = 0;
    let mut custom_open = false;
    while let Some(t) = tags.get(i) {
        if t.code == 9 {
            let name = t.str().trim_start_matches('$').to_ascii_uppercase();
            i += 1;
            let mut vals: Vec<&Tag> = Vec::new();
            while let Some(v) = tags.get(i) {
                if v.code == 9 {
                    break;
                }
                vals.push(v);
                i += 1;
            }
            // One pair of variables for each custom property: its name, then its value.
            if name == "CUSTOMPROPERTYTAG" {
                d.header.custom_properties.push((vals.first().map(|t| decode_contents(&t.str())).unwrap_or_default(), String::new()));
                custom_open = true;
                continue;
            }
            if name == "CUSTOMPROPERTY" {
                if let (true, Some((_, value)), Some(t)) = (custom_open, d.header.custom_properties.last_mut(), vals.first()) {
                    *value = decode_contents(&t.str());
                }
                custom_open = false;
                continue;
            }
            // Legacy files keep spacing in HEADER; modern *ACTIVE VPORT entries override it.
            if matches!(name.as_str(), "SNAPUNIT" | "GRIDUNIT") {
                let (Some(x), Some(y)) = (vals.iter().find(|t| t.code == 10), vals.iter().find(|t| t.code == 20)) else { continue };
                let p = Vec2::new(x.f64(), y.f64());
                if p.is_finite() && if name == "GRIDUNIT" { p.x >= 0.0 && p.y >= 0.0 } else { p.x > 0.0 && p.y > 0.0 } {
                    d.header.set(&name, HVal::Point(p.to3(0.0)));
                }
                continue;
            }
            let hv = match vals.as_slice() {
                [x, y, z] if x.code == 10 => HVal::Point(Vec3::new(x.f64(), y.f64(), z.f64())),
                [x, y] if x.code == 10 => HVal::Point(Vec3::new(x.f64(), y.f64(), 0.0)),
                [v] => match &v.value {
                    craft_dxf::Value::Real(r) => HVal::Real(*r),
                    craft_dxf::Value::Int(n) => HVal::Int(*n),
                    craft_dxf::Value::Bool(b) => HVal::Int(i64::from(*b)),
                    other => HVal::Str(other.as_str()),
                },
                _ => continue,
            };
            // $DIMDSEP holds a character code; the dimension style holds the character.
            let hv = match hv {
                HVal::Int(n) if name == "DIMDSEP" => match u32::try_from(n).ok().and_then(char::from_u32).filter(|c| !c.is_control()) {
                    Some(c) => HVal::Str(c.to_string()),
                    None => continue,
                },
                // $DIMJOGANG is in radians; the variable (like the style) holds degrees.
                HVal::Real(r) if name == "DIMJOGANG" => HVal::Real((r.to_degrees() * 1e9).round() / 1e9),
                // $ANGBASE is in degrees (a drawing measured from north has 90.0); the variable
                // holds radians.
                HVal::Real(r) if name == "ANGBASE" => HVal::Real(r.to_radians()),
                HVal::Str(s) if PROPERTY_VARS.contains(&name.as_str()) => HVal::Str(decode_contents(&s)),
                hv => hv,
            };
            d.header.set(&name, hv);
        } else {
            i += 1;
        }
    }
}

/// The header variables that hold the drawing's properties, text a program shows as typed.
pub(crate) const PROPERTY_VARS: &[&str] = &["TITLE", "SUBJECT", "AUTHOR", "KEYWORDS", "COMMENTS", "REVISIONNUMBER", "HYPERLINKBASE", "LASTSAVEDBY"];

/// Comments read from a DWG: its DXF rendition has `\P` for a line break. The start of a folder's
/// name in a path (`C:\Plans`, `C:\My Drawings\Plans`) looks the same and is left alone, so a line
/// that ends in a path keeps the `\P` after it. A path without a drive or server (`Jobs\Plans`)
/// can't be told from a line break here.
pub(super) fn dwg_comments(d: &mut Drawing) {
    let Some(s) = d.header.get("COMMENTS").and_then(HVal::as_str).filter(|s| s.contains("\\P")) else { return };
    let mut parts = s.split("\\P");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let word = out.rsplit(char::is_whitespace).next().unwrap_or_default();
        // A folder's name can have spaces, so a path may have started earlier in the line.
        let line = out.rsplit('\n').next().unwrap_or_default();
        let in_path = (line.contains(":\\") || line.contains("\\\\")) && part.starts_with(char::is_lowercase);
        let path = word.ends_with(':') && word.len() == 2 || word.contains(":\\") || word.starts_with("\\\\") || in_path;
        out.push_str(if path { "\\P" } else { "\n" });
        out.push_str(part);
    }
    d.header.set("COMMENTS", HVal::Str(out));
}

/// True when a style record carries `AcadAnnotative` xdata with the annotative flag set.
fn annotative(tags: &[Tag]) -> bool {
    let list = crate::dxf_ext::xdata_list(crate::dxf_ext::xdata(tags, "AcadAnnotative"), "AnnotativeData");
    list.iter().filter(|t| t.code == 1070).nth(1).is_some_and(|t| t.i64() != 0)
}

/// A text style's font: CADCraft's own font name from `CADCRAFT` xdata (`1000 FONT`, name)
/// while the font file is still the `txt` or Windows font written for other readers; the TrueType
/// family of the style's `ACAD` xdata (`1000` typeface) when it has no font file (how AutoCAD
/// stores TrueType styles); otherwise the file.
fn style_font(tags: &[Tag], file: String) -> String {
    if file.trim().is_empty()
        && let Some(face) =
            crate::dxf_ext::xdata(tags, "ACAD").iter().find(|t| t.code == 1000).map(|t| t.str().trim().to_string()).filter(|f| !f.is_empty())
    {
        return face;
    }
    let x = crate::dxf_ext::xdata(tags, crate::dxf_ext::APP);
    let own = x.windows(2).find_map(|w| match w {
        [m, n] if m.code == 1000 && m.str() == "FONT" && n.code == 1000 => Some(n.str()),
        _ => None,
    });
    let stem = file.trim().to_ascii_lowercase();
    let base = stem.rsplit(['/', '\\']).next().unwrap_or_default();
    match own {
        Some(name) if !name.trim().is_empty() && (stem == "txt" || stem == "txt.shx" || windows_font(&name) == Some(base)) => name,
        _ => file,
    }
}

/// Load symbol tables and resolve handle references, indexing layer names for case-insensitive updates.
pub(super) fn tables(tags: &[Tag], d: &mut Drawing, rx: &mut Rx) -> crate::Result<()> {
    let recs = record_slices(tags);
    let count = recs.len();
    // STYLE handle → name, or the shape file of an unnamed shape style (linetype elements).
    let ltype_styles: HashMap<String, String> = recs
        .iter()
        .filter(|(k, _)| k == "STYLE")
        .filter_map(|(_, tg)| {
            let t = T(tg);
            let name = t.s(2).filter(|n| !n.trim().is_empty());
            Some((t.s(5)?.trim().to_ascii_uppercase(), name.or_else(|| t.s(3))?))
        })
        .collect();
    // Handle maps first: DIMSTYLE records refer to text styles and arrow blocks by handle.
    index_table_handles(&recs, rx);
    let mut active_vport = false;
    // Index of layers already appended, by lower-cased name, so each LAYER record updates or
    // appends in O(1) instead of scanning the growing layer list — otherwise many distinct layer
    // names make import quadratic (CWE-407).
    let mut layer_index: HashMap<String, usize> = d.layers.iter().enumerate().map(|(i, l)| (l.name.to_ascii_lowercase(), i)).collect();
    // The same for linetypes (first definition wins) and text styles (last definition wins).
    let mut linetype_names: std::collections::HashSet<String> = d.linetypes.iter().map(|l| l.name.to_ascii_lowercase()).collect();
    let mut style_index: HashMap<String, usize> = d.text_styles.iter().enumerate().map(|(i, s)| (s.name.to_ascii_lowercase(), i)).collect();
    // And for dimension styles, views and UCSs (a later record replaces the first of its name),
    // and viewport configurations (a record adds a tile to the first of its name).
    let mut dim_style_names = ByName::new(&d.dim_styles, |s| &s.name);
    let mut view_names = ByName::new(&d.views, |v| &v.name);
    let mut ucs_names = ByName::new(&d.ucss, |u| &u.name);
    let mut vport_names = ByName::new(&d.vports, |c| &c.name);
    for (i, (kind, tg)) in recs.into_iter().enumerate() {
        if i % Rx::RECORDS_PER_CHECK == 0 {
            rx.check_record(i)?;
        }
        let t = T(tg);
        match kind.as_str() {
            "LAYER" => {
                let name = t.s(2).unwrap_or_default();
                if name.is_empty() || d.layers.len() >= MAX_OBJECTS {
                    continue;
                }
                let aci = t.i(62).unwrap_or(7);
                let flags = t.i(70).unwrap_or(0);
                let mut l = Layer {
                    name: name.clone(),
                    color: Color::Index(aci.unsigned_abs().clamp(1, 255) as u8),
                    linetype: t.s(6).unwrap_or_else(|| "Continuous".into()),
                    lineweight: t.i(370).map(|v| Lineweight::from_dxf(v as i16)).unwrap_or(Lineweight::Default),
                    on: aci >= 0,
                    frozen: flags & 1 != 0,
                    locked: flags & 4 != 0,
                    vp_freeze_new: flags & 2 != 0,
                    plot: t.i(290).unwrap_or(1) != 0,
                    ..Layer::default()
                };
                if let Some(tc) = t.i(420) {
                    l.color = Color::True(Rgb::from_u32(tc as u32));
                }
                if let Some(n) = t.s(390).and_then(|h| rx.pstyles.get(&h.trim().to_ascii_uppercase())) {
                    l.plot_style = n.clone();
                }
                let alpha = crate::dxf_ext::xdata(tg, crate::dxf_ext::LAYER_TRANSPARENCY_APP).iter().find(|x| x.code == 1071);
                if let Some(pct) = alpha.and_then(|x| crate::dxf_ext::transparency_from_dxf(x.i64())) {
                    l.transparency = pct;
                }
                if let Some(desc) = crate::dxf_ext::xdata(tg, crate::dxf_ext::LAYER_DESCRIPTION_APP).iter().filter(|x| x.code == 1000).nth(1) {
                    l.description = desc.str();
                }
                match layer_index.get(&name.to_ascii_lowercase()) {
                    Some(&i) => {
                        if let Some(x) = d.layers.get_mut(i) {
                            *x = l;
                        }
                    }
                    None => {
                        layer_index.insert(name.to_ascii_lowercase(), d.layers.len());
                        d.layers.push(l);
                    }
                }
            }
            "LTYPE" => {
                let name = t.s(2).unwrap_or_default();
                if name.is_empty() || linetype_names.contains(&name.to_ascii_lowercase()) || d.linetypes.len() >= MAX_OBJECTS {
                    continue;
                }
                linetype_names.insert(name.to_ascii_lowercase());
                let (pattern, cut) = ltype_pattern(tg, &ltype_styles);
                rx.linetypes_cut = rx.linetypes_cut.saturating_add(usize::from(cut));
                d.linetypes.push(Linetype { name, description: t.s(3).unwrap_or_default(), pattern });
            }
            "STYLE" => {
                let name = t.s(2).unwrap_or_default();
                if name.is_empty() || d.text_styles.len() >= MAX_OBJECTS {
                    continue;
                }
                // 70 bit 4: vertical; 71 bits 2/4: backwards / upside down.
                let gen_flags = t.i(71).unwrap_or(0);
                let st = TextStyle {
                    name: name.clone(),
                    font: style_font(tg, t.s(3).unwrap_or_default()),
                    big_font: t.s(4).unwrap_or_default(),
                    height: t.fd(40, 0.0),
                    last_height: t.fd(42, TextStyle::default().last_height),
                    width_factor: t.fd(41, 1.0),
                    oblique: t.fd(50, 0.0).to_radians(),
                    backwards: gen_flags & 2 != 0,
                    upside_down: gen_flags & 4 != 0,
                    vertical: t.i(70).unwrap_or(0) & 4 != 0,
                    annotative: annotative(tg),
                };
                match style_index.get(&name.to_ascii_lowercase()).and_then(|&i| d.text_styles.get_mut(i)) {
                    Some(x) => *x = st,
                    None => {
                        style_index.insert(name.to_ascii_lowercase(), d.text_styles.len());
                        d.text_styles.push(st);
                    }
                }
            }
            // The first *ACTIVE viewport holds the current snap/grid settings.
            "VPORT" if !active_vport && t.s(2).is_some_and(|n| n.trim().eq_ignore_ascii_case("*ACTIVE")) => {
                active_vport = true;
                vport_record(d, &mut vport_names, &t, true);
                for (name, code) in [("SNAPUNIT", 14), ("GRIDUNIT", 15)] {
                    if let (Some(x), Some(y)) = (t.f(code), t.f(code + 10)) {
                        let p = Vec2::new(x, y);
                        if p.is_finite() && if name == "GRIDUNIT" { p.x >= 0.0 && p.y >= 0.0 } else { p.x > 0.0 && p.y > 0.0 } {
                            d.header.set(name, HVal::Point(p.to3(0.0)));
                        }
                    }
                }
                if let (Some(x), Some(y)) = (t.f(13), t.f(23))
                    && x.is_finite()
                    && y.is_finite()
                {
                    d.header.set("SNAPBASE", HVal::Point(Vec3::new(x, y, 0.0)));
                }
                ucsicon(d, &t);
                circle_sides(d, &t);
                if let Some(a) = t.f(50).filter(|a| a.is_finite()) {
                    d.header.set_f64("SNAPANG", a);
                }
            }
            "VIEW" => {
                let name = t.s(2).unwrap_or_default();
                let (h, w) = (t.fd(40, 0.0), t.fd(41, 0.0));
                if name.is_empty() || !(h.is_finite() && w.is_finite() && h > 0.0 && w > 0.0) || d.views.len() >= MAX_OBJECTS {
                    continue;
                }
                let twist = t.f(50).map_or(0.0, |a| cadcraft_geom::norm_angle(a.to_radians()));
                // The view centre 10/20 is in display coordinates, whose origin is the target 12/22/32.
                let center = t.view_center(10, 12, twist);
                if !(center.x.is_finite() && center.y.is_finite()) {
                    continue;
                }
                let x = crate::dxf_ext::xdata(tg, crate::dxf_ext::APP);
                let field = |key: &str| {
                    x.iter().position(|t| t.code == 1000 && t.str() == key).and_then(|i| x.get(i + 1)).filter(|t| t.code == 1000).map(Tag::str)
                };
                // 70 bit 1: a paper space view; its layout is CADCraft xdata.
                let layout = (t.i(70).unwrap_or(0) & 1 != 0).then(|| field("LAYOUT").unwrap_or_default());
                let layer_state = field("LAYERSTATE");
                let v = NamedView { name: name.clone(), center, height: h, width: w, layer_state, twist, layout, view3d: view3d(&t) };
                view_names.put(&mut d.views, &name, v);
            }
            "UCS" => {
                let name = t.s(2).unwrap_or_default();
                let (origin, x_axis, y_axis) = (t.p(10), t.p(11), t.p(12));
                let finite = [origin, x_axis, y_axis].iter().all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
                if name.is_empty() || !finite || d.ucss.len() >= MAX_OBJECTS {
                    continue;
                }
                let u = Ucs { name: name.clone(), origin, x_axis, y_axis };
                ucs_names.put(&mut d.ucss, &name, u);
            }
            "DIMSTYLE" => {
                let name = t.s(2).unwrap_or_default();
                if name.is_empty() || d.dim_styles.len() >= MAX_OBJECTS {
                    continue;
                }
                // Every variable with a DIMSTYLE group code; values the style can't take are
                // left at their defaults.
                let mut fields = serde_json::Map::new();
                // The first 70 is the record's flags; a later one is DIMTFILLCLR.
                let flags = tg.iter().position(|x| x.code == 70);
                for (i, tag) in tg.iter().enumerate().take_while(|(_, x)| x.code < 1000) {
                    if Some(i) == flags {
                        continue;
                    }
                    let Some((field, kind)) = crate::dxf_ext::dim_field(tag.code) else { continue };
                    if let Some(v) = crate::dxf_ext::decode(kind, tag, &rx.styles, &rx.brs, &rx.ltypes) {
                        fields.insert(field.to_string(), v);
                    }
                }
                // The xdata overrides the group: the DWG bridge supplies a zero group for what a
                // DWG has no field for (DIMFXL before 2007), and our xdata has the value. Not the
                // jog angle, which our files can carry in both (for older CADCraft versions):
                // another editor may have changed the group but left the xdata as it was, so there
                // the xdata only stands in for a missing or unusable group.
                for (field, v) in crate::dxf_ext::read_newer_dimvars(tg, &rx.styles, &rx.brs, &rx.ltypes) {
                    if field == "jogAngle" {
                        fields.entry(field).or_insert(v);
                    } else {
                        fields.insert(field, v);
                    }
                }
                crate::dxf_ext::restore_true_colors(tg, &mut fields);
                rx.set_dim_colors.insert(name.to_ascii_uppercase(), crate::dxf_ext::read_set_dim_colors(tg));
                let mut st = DimStyle { name: name.clone(), annotative: annotative(tg), ..DimStyle::default() };
                st.apply_fields(&fields);
                dim_style_names.put(&mut d.dim_styles, &name, st);
            }
            "VPORT" => vport_record(d, &mut vport_names, &t, false),
            _ => {}
        }
    }
    // One *Active viewport is no tiling: its single tile is not a configuration to switch to. Its
    // view was kept in the HEADER pair as it was read (see `vport_record`), and the record stays
    // only for its view twist (see `cadcraft_engine::DocState`).
    d.vports.retain(|c| c.tiles.len() > usize::from(c.is_active()) || c.tiles.first().is_some_and(|t| t.twist != 0.0));
    rx.records_done = rx.records_done.saturating_add(count);
    Ok(())
}

/// The 3D view a VIEW record gives; `None` for a plan view, or when its direction, target or
/// centre is unusable.
fn view3d(t: &T) -> Option<View3d> {
    let f = |code: i32, absent: f64| t.0.iter().find(|x| x.code == code).map_or(Some(absent), Tag::checked_f64);
    let p = |code: i32| Some(Vec3::new(f(code, 0.0)?, f(code + 10, 0.0)?, f(code + 20, 0.0)?));
    let (direction, target, center) = (p(11)?, p(12)?, Vec2::new(f(10, 0.0)?, f(20, 0.0)?));
    let unit = direction.normalized();
    if unit == Vec3::ZERO || (unit.z > 0.0 && unit.xy().len() < cadcraft_geom::EPS) {
        return None;
    }
    // Perspective and clipping mean nothing without their lens and distances.
    let camera = || Some((f(42, 50.0).filter(|l| *l > 0.0)?, f(43, 0.0)?, f(44, 0.0)?, t.i(71).unwrap_or(0) & 0b1_0111));
    let (lens_length, front_clip, back_clip, mode) = camera().unwrap_or((50.0, 0.0, 0.0, 0));
    Some(View3d { direction, target, center, lens_length, front_clip, back_clip, mode })
}

fn index_table_handles(recs: &[(String, &[Tag])], rx: &mut Rx) {
    // Per-handle counters for generated blank-record names (see below).
    let mut generated_seq: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut array_handles: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    for (kind, tags) in recs {
        let table = T(tags);
        // Proxy graphics count every LAYER and LTYPE record, so one without a handle or a name
        // keeps its place in the index lists (an empty name) and the records after it don't
        // shift (#3094).
        if table.s(5).is_none() || table.s(2).is_none() {
            let name = table.s(2).unwrap_or_default();
            match kind.as_str() {
                "LAYER" => rx.proxy_tables.layers.push(name),
                "LTYPE" if !name.eq_ignore_ascii_case("ByBlock") && !name.eq_ignore_ascii_case("ByLayer") => rx.proxy_tables.linetypes.push(name),
                _ => {}
            }
            continue;
        }
        let (Some(handle), Some(name)) = (table.s(5), table.s(2)) else { continue };
        match kind.as_str() {
            "STYLE" => {
                rx.proxy_tables.styles.push((name.clone(), table.s(3).unwrap_or_default()));
                rx.styles.insert(handle.trim().to_ascii_uppercase(), name);
            }
            "BLOCK_RECORD" => {
                let units = table.i(70).and_then(|units| u8::try_from(units).ok()).unwrap_or(0);
                let props = BlockProps {
                    units,
                    explodable: table.i(280).unwrap_or(1) != 0,
                    scale_uniformly: table.i(281).unwrap_or(0) != 0,
                    annotative: annotative(tags),
                };
                // An unnamed record is indexed under the generated name its block is
                // kept under, so its properties and array parameters still resolve.
                // The allocation avoids explicit BLOCK names (and repeats of it),
                // so the indexed name can never be an explicit block's.
                let name = if name.is_empty() {
                    let key = handle.trim().to_ascii_uppercase();
                    let seq = generated_seq.entry(key.clone()).or_insert(0);
                    loop {
                        let cand = if *seq == 0 { format!("$TD_AUDIT_GENERATED_({key})") } else { format!("$TD_AUDIT_GENERATED_({key}#{seq})") };
                        *seq += 1;
                        if !rx.explicit_block_names.contains(&cand.to_ascii_uppercase()) {
                            break cand;
                        }
                    }
                } else {
                    name
                };
                rx.block_props.insert(name.to_ascii_uppercase(), props);
                if let Some((array, handles)) = crate::dxf_ext::read_array(tags) {
                    rx.block_arrays.insert(name.to_ascii_uppercase(), array);
                    array_handles.insert(name.to_ascii_uppercase(), handles);
                }
                rx.brs.insert(handle.trim().to_ascii_uppercase(), name);
            }
            "LTYPE" => {
                if !name.eq_ignore_ascii_case("ByBlock") && !name.eq_ignore_ascii_case("ByLayer") {
                    rx.proxy_tables.linetypes.push(name.clone());
                }
                rx.ltypes.insert(handle.trim().to_ascii_uppercase(), name);
            }
            "LAYER" => {
                rx.proxy_tables.layers.push(name.clone());
                rx.layers.insert(handle.trim().to_ascii_uppercase(), name);
            }
            "UCS" => {
                rx.ucs_names.entry(name.to_ascii_uppercase()).or_insert_with(|| name.clone());
                rx.ucss.insert(handle.trim().to_ascii_uppercase(), name);
            }
            _ => {}
        }
    }
    // Once every block record is known.
    for (block, handles) in array_handles {
        if let Some(array) = rx.block_arrays.get_mut(&block) {
            crate::dxf_ext::follow_array_blocks(array, &handles, |h| rx.brs.get(h));
        }
    }
}

/// The `*ACTIVE` VPORT's UCSICON setting (group 74: bit 1 the icon shown, bit 2 at the UCS origin).
fn ucsicon(d: &mut Drawing, t: &T) {
    if let Some(v) = t.i(74) {
        d.header.set_i64("UCSICON", v.clamp(0, 3));
    }
}

/// The `*ACTIVE` VPORT's group 72 ("Circle sides"), kept so that a save writes it back
/// ([`crate::dxf_ext::VPORT_CIRCLE_SIDES_KEY`]); one that is not a 16-bit integer is left out.
fn circle_sides(d: &mut Drawing, t: &T) {
    if let Some(v) = t.i(72).and_then(crate::dxf_ext::circle_sides) {
        d.header.set_i64(crate::dxf_ext::VPORT_CIRCLE_SIDES_KEY, v);
    }
}

/// Most tiles a viewport configuration keeps.
const MAX_VPORT_TILES: usize = 64;

/// A VPORT record: one tile of the configuration it names (`*ACTIVE` the one shown). Corners
/// are fractions of the drawing area; unusable tiles are skipped. `first_active`: this is the
/// file's first `*ACTIVE` record, the one whose view is the drawing's saved view. `names`: the
/// configurations read so far by name.
fn vport_record(d: &mut Drawing, names: &mut ByName, t: &T, first_active: bool) {
    let name = t.s(2).map(|n| n.trim().to_string()).unwrap_or_default();
    // View twist (group 51, degrees).
    let twist = t.f(51).map_or(0.0, |a| cadcraft_geom::norm_angle(a.to_radians()));
    // The view centre 12/22 is in display coordinates, whose origin is the view target 17/27/37.
    let (min, max, center) = (t.p(10).xy(), t.p(11).xy(), t.view_center(12, 17, twist));
    // A modern file keeps the view it was saved at in the first `*ACTIVE` record (12/22 centre,
    // 40 height) as well as in the HEADER pair, and as with the snap and grid spacing the record
    // is the newer of the two and wins (#1602). A record that leaves the centre out has no view
    // to give -- `p` reads a missing coordinate as zero -- so the header pair stays.
    // From the caller, which knows the record's place: whether a tile was kept for an earlier
    // `*ACTIVE` record says nothing when that record's tile was unusable.
    let first_active = first_active && name.eq_ignore_ascii_case(VportConfig::ACTIVE);
    let centred = t.f(12).is_some() && t.f(22).is_some();
    let height = t.fd(40, 0.0);
    let unit = |v: f64| v.is_finite() && (-1e-9..=1.0 + 1e-9).contains(&v);
    // One record carries two separate things: where the tile sits on the screen (10/11) and the
    // view it shows (12/22, 40). They are judged apart, because a record can hold a usable view
    // with a tile rectangle that is not usable -- a first `*ACTIVE` like that used to return
    // before the view was read, so a file whose header has no view opened on the extent fit
    // instead of where it was saved (noted in review).
    let view_ok = center.is_finite() && height.is_finite() && height > 0.0;
    let tile_ok = [min.x, min.y, max.x, max.y].into_iter().all(unit) && max.x > min.x + 1e-6 && max.y > min.y + 1e-6;
    if name.is_empty() {
        return;
    }
    if first_active && centred && view_ok {
        d.header.set_saved_view(center, height);
    }
    if !view_ok || !tile_ok {
        return;
    }
    let aspect = t.f(41).filter(|a| a.is_finite() && *a > 0.0).unwrap_or(0.0);
    let clamp = |p: Vec2| Vec2::new(p.x.clamp(0.0, 1.0), p.y.clamp(0.0, 1.0));
    let tile = VportTile { min: clamp(min), max: clamp(max), center, height, aspect, twist };
    let name = if name.eq_ignore_ascii_case(VportConfig::ACTIVE) { VportConfig::ACTIVE.to_string() } else { name };
    let room = d.vports.len() < MAX_OBJECTS;
    match names.position(&name).and_then(|i| d.vports.get_mut(i)) {
        Some(c) if c.tiles.len() < MAX_VPORT_TILES => c.tiles.push(tile),
        Some(_) => {}
        None if room => {
            let config = VportConfig { name: name.clone(), tiles: vec![tile] };
            names.put(&mut d.vports, &name, config);
        }
        None => {}
    }
}

/// The dash elements of an LTYPE record with their embedded text and shapes (DXF Reference,
/// LTYPE): each `49` length starts an element; `74` type flags (1 absolute rotation, 2 text,
/// 4 shape), `75` shape number, `340` STYLE, `46` scale, `50` rotation (radians), `44`/`45`
/// offset and `9` text follow it.
///
/// At most [`MAX_LINETYPE_ELEMENTS`] elements are read, the cap a `.lin` file has: the rest of
/// the pattern, with the text and shapes of its elements, is dropped and `true` comes back so
/// the reader can say so. The renderer copies and walks the whole pattern for every object
/// drawn with it, so an uncapped pattern made each redraw and export cost grow with its length.
fn ltype_pattern(tags: &[Tag], styles: &HashMap<String, String>) -> (Vec<DashElement>, bool) {
    let mut out: Vec<DashElement> = Vec::new();
    for t in tags.iter().take_while(|t| t.code < 1000) {
        if t.code == 49 {
            if out.len() >= MAX_LINETYPE_ELEMENTS {
                return (out, true);
            }
            out.push(DashElement::dash(t.f64()));
            continue;
        }
        let Some(el) = out.last_mut() else { continue };
        let complex = el.text.is_some() || el.shape.is_some();
        let v = t.f64();
        match t.code {
            74 => {
                let flags = t.i64();
                el.absolute = flags & 1 != 0;
                if flags & 2 != 0 {
                    el.text = Some(String::new());
                } else if flags & 4 != 0 {
                    el.shape = Some(0);
                }
            }
            75 if el.shape.is_some() => el.shape = Some(u16::try_from(t.i64()).unwrap_or(0)),
            340 if complex => el.style = styles.get(&t.str().trim().to_ascii_uppercase()).filter(|n| !n.trim().is_empty()).cloned(),
            9 if el.text.is_some() => el.text = Some(t.str()),
            46 if complex && v.is_finite() => el.scale = v,
            50 if complex && v.is_finite() => el.rotation = v,
            44 if complex && v.is_finite() => el.offset.x = v,
            45 if complex && v.is_finite() => el.offset.y = v,
            _ => {}
        }
    }
    (out, false)
}
