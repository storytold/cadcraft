use super::assoc::std_assoc_refs;
use super::blocks::{arrow_block_entities, dim_block_plan, reuse_handles, table_block_entities};
use super::common::annotative_xdata;
use super::ctx::{AssocObj, Ctx};
use super::entity::{entity, hatch_reactors};
use super::header::{code_page, header_vars, model_ucs};
use super::layout::{paper_views, record_head, sheet_first, table_head, table_head_x, vport_table};
use super::objects::{cadcraft_fonts_name, group_obj, mleader_style_obj, scale_list, table_style_obj};
use super::{
    Block, Color, DimStyle, DimVal, Drawing, Entity, EntityKind, EntityStore, Group, HVal, Handle, HashMap, HashSet, Layout, MLeaderStyle, PageSetup,
    Space, TableStyle, Tag, Ucs, Vec2, Vec3, Version, W, dxf_ext,
};
use super::{entity_handles, structural_start};
use cadcraft_doc::foreign::{Foreign, ForeignObject};
use cadcraft_doc::{NamedPageSetup, RawTag, View3d};
use cadcraft_render::dim_block_entities;

struct TableWritePlan<'a> {
    d: &'a Drawing,
    version: Version,
    cx: &'a mut Ctx,
    ext: cadcraft_geom::Bounds2,
    /// The most dash elements a linetype is written with (a DWG's count is one byte); `None`
    /// writes every element.
    max_dashes: Option<usize>,
}

/// The tables; the LTYPE handles by upper-case name, and how many linetypes were written with
/// only their first `plan.max_dashes` elements.
fn write_tables(w: &mut W, plan: TableWritePlan<'_>) -> (HashMap<String, String>, usize) {
    let d = plan.d;
    let version = plan.version;
    let bridge = plan.cx.bridge;
    let cx = plan.cx;
    let ext = plan.ext;
    // ---------------- TABLES ----------------
    w.s(0, "SECTION");
    w.s(2, "TABLES");
    vport_table(w, d, ext);
    // LTYPE. Embedded text and shapes point at STYLE records (340), which get their handles
    // in the STYLE table below: (tag position, style name, is a shape) are filled in there.
    let mut ltype_handles: HashMap<String, String> = HashMap::new();
    let mut ltype_style_refs: Vec<(usize, Option<String>, bool)> = Vec::new();
    let mut linetypes_cut = 0usize;
    let th = table_head(w, "LTYPE", d.linetypes.len());
    for lt in &d.linetypes {
        let pattern = plan.max_dashes.and_then(|max| lt.pattern.get(..max)).unwrap_or(&lt.pattern);
        if pattern.len() < lt.pattern.len() {
            linetypes_cut = linetypes_cut.saturating_add(1);
        }
        let h = record_head(w, "LTYPE", &th, "AcDbLinetypeTableRecord");
        ltype_handles.entry(lt.name.to_ascii_uppercase()).or_insert(h.clone());
        cx.ltypes.entry(lt.name.to_ascii_uppercase()).or_insert(h);
        w.s(2, &lt.name);
        w.i(70, if crate::dxf_xref::dependent(&lt.name) { 48 } else { 0 });
        w.s(3, &lt.description);
        w.i(72, 65);
        w.i(73, pattern.len() as i64);
        w.f(40, pattern.iter().map(|el| el.length.abs()).sum());
        for el in pattern {
            w.f(49, el.length);
            // 74: 2 = text, 4 = shape, + 1 when the rotation is absolute (DXF Reference, LTYPE).
            let (kind, shape) = match (&el.text, el.shape) {
                (Some(_), _) => (2, 0),
                (None, Some(n)) => (4, n),
                (None, None) => (0, 0),
            };
            if kind == 0 {
                w.i(74, 0);
                continue;
            }
            w.i(74, kind | i64::from(el.absolute));
            w.i(75, i64::from(shape));
            ltype_style_refs.push((w.t.len(), el.style.clone(), kind == 4));
            w.s(340, "0");
            w.f(46, el.scale);
            w.f(50, el.rotation);
            w.f(44, el.offset.x);
            w.f(45, el.offset.y);
            if let Some(t) = &el.text {
                w.s(9, t.clone());
            }
        }
    }
    w.s(0, "ENDTAB");
    write_layer_table(w, d, &mut cx.layer_states, bridge);
    // STYLE. Linetype shapes from a shape file that isn't a text style get an unnamed shape
    // style record (70 bit 1) naming the file.
    let mut shape_files: Vec<String> = Vec::new();
    for (_, style, shape) in &ltype_style_refs {
        let Some(f) = style.as_deref().map(str::trim).filter(|f| *shape && !f.is_empty() && d.text_style(f).is_none()) else { continue };
        if !shape_files.iter().any(|x| x.eq_ignore_ascii_case(f)) {
            shape_files.push(f.to_string());
        }
    }
    let th = table_head(w, "STYLE", d.text_styles.len() + shape_files.len());
    for s in &d.text_styles {
        let h = record_head(w, "STYLE", &th, "AcDbTextStyleTableRecord");
        cx.styles.entry(s.name.to_ascii_uppercase()).or_insert(h);
        w.s(2, &s.name);
        // 70 bit 4: vertical; 71 bits 2/4: backwards / upside down.
        w.i(70, if s.vertical { 4 } else { 0 });
        w.f(40, s.height);
        w.f(41, s.width_factor);
        w.f(50, s.oblique.to_degrees());
        w.i(71, if s.backwards { 2 } else { 0 } | if s.upside_down { 4 } else { 0 });
        w.f(42, s.last_height);
        // The built-in font goes out as `txt`, which every reader has, and a Linux font as its
        // Windows one with portable fonts; CADCraft's own name travels in `CADCRAFT` xdata
        // (`1000 FONT`, name) so the style reopens with it.
        let file = if s.font == cadcraft_fonts_name() { "txt" } else { cadcraft_fonts::windows::written_font(&s.font, d.portable_fonts) };
        w.s(3, file);
        w.s(4, &s.big_font);
        if s.annotative {
            annotative_xdata(w);
        }
        if file != s.font {
            w.s(1001, dxf_ext::APP);
            w.s(1000, "FONT");
            w.s(1000, dxf_ext::xdata_str(&s.font, bridge));
        }
    }
    let mut shape_handles: HashMap<String, String> = HashMap::new();
    for f in &shape_files {
        let h = record_head(w, "STYLE", &th, "AcDbTextStyleTableRecord");
        shape_handles.insert(f.to_ascii_uppercase(), h);
        w.s(2, "");
        w.i(70, 1);
        w.f(40, 0.0);
        w.f(41, 1.0);
        w.f(50, 0.0);
        w.i(71, 0);
        w.f(42, 0.2);
        w.s(3, f.clone());
        w.s(4, "");
    }
    w.s(0, "ENDTAB");
    // Linetype text and shapes without a known style use Standard (else the first style).
    let fallback_style = cx.style("Standard").or_else(|| d.text_styles.first().and_then(|s| cx.style(&s.name))).unwrap_or_else(|| "0".into());
    for (pos, style, shape) in ltype_style_refs {
        let name = style.as_deref().map(str::trim).unwrap_or_default();
        let h = shape.then(|| shape_handles.get(&name.to_ascii_uppercase()).cloned()).flatten().or_else(|| cx.style(name));
        if let Some(t) = w.t.get_mut(pos) {
            *t = Tag::s(340, h.unwrap_or_else(|| fallback_style.clone()));
        }
    }
    // VIEW: named views (DXF Reference, VIEW). A view's layer state is CADCraft xdata.
    let th = table_head(w, "VIEW", d.views.len());
    for v in &d.views {
        record_head(w, "VIEW", &th, "AcDbViewTableRecord");
        w.s(2, &v.name);
        w.i(70, i64::from(v.layout.is_some()));
        w.f(40, v.height);
        let twist = cadcraft_geom::norm_angle(v.twist);
        // A plan view, unless the file gave a 3D one.
        let view = v.view3d.unwrap_or_else(|| View3d {
            direction: Vec3::Z,
            target: Vec3::ZERO,
            center: dxf_ext::model_center_to_dcs(v.center, twist),
            lens_length: 50.0,
            front_clip: 0.0,
            back_clip: 0.0,
            mode: 0,
        });
        w.p2(10, view.center);
        w.f(41, v.width);
        w.p(11, view.direction);
        w.p(12, view.target);
        w.f(42, view.lens_length);
        w.f(43, view.front_clip);
        w.f(44, view.back_clip);
        w.f(50, twist.to_degrees());
        w.i(71, view.mode);
        w.i(281, 0);
        w.i(72, 0);
        let xdata = [("LAYERSTATE", v.layer_state.as_deref()), ("LAYOUT", v.layout.as_deref().filter(|l| !l.is_empty()))];
        if xdata.iter().any(|(_, x)| x.is_some()) {
            w.s(1001, dxf_ext::APP);
            for (key, value) in xdata {
                if let Some(value) = value {
                    w.s(1000, key);
                    w.s(1000, dxf_ext::xdata_str(value, bridge));
                }
            }
        }
    }
    w.s(0, "ENDTAB");
    // UCS: named user coordinate systems (DXF Reference, UCS).
    let th = table_head(w, "UCS", d.ucss.len());
    for u in &d.ucss {
        let h = record_head(w, "UCS", &th, "AcDbUCSTableRecord");
        w.ucss.insert(u.name.to_ascii_uppercase(), h);
        w.s(2, &u.name);
        w.i(70, 0);
        w.p(10, u.origin);
        w.p(11, u.x_axis);
        w.p(12, u.y_axis);
        w.i(79, 0);
        w.f(146, 0.0);
    }
    w.s(0, "ENDTAB");
    // The active VPORT's named UCS (written before this table had handles).
    for (i, name) in std::mem::take(&mut w.vport_ucs) {
        let h = w.ucss.get(&name).cloned();
        if let (Some(h), Some(t)) = (h, w.t.get_mut(i)) {
            *t = Tag::s(345, h);
        }
    }
    let apps = ["ACAD", dxf_ext::APP, "AcadAnnotative", dxf_ext::LAYER_TRANSPARENCY_APP, dxf_ext::LAYER_DESCRIPTION_APP];
    let th = table_head(w, "APPID", apps.len());
    for app in apps {
        record_head(w, "APPID", &th, "AcDbRegAppTableRecord");
        w.s(2, app);
        w.i(70, 0);
    }
    w.s(0, "ENDTAB");
    write_dimstyles(w, d, cx, version);
    (ltype_handles, linetypes_cut)
}

/// The LAYER table; when the drawing has layer states AutoCAD can hold, the table's extension
/// dictionary holds them (written with the objects, [`crate::dxf_layer_states`]).
fn write_layer_table(w: &mut W, d: &Drawing, states: &mut crate::dxf_layer_states::Plan, bridge: bool) {
    let xdict = (!states.is_empty()).then(|| states.xdict.clone());
    let th = table_head_x(w, "LAYER", d.layers.len(), xdict.as_deref());
    states.table.clone_from(&th);
    for l in &d.layers {
        let lh = record_head(w, "LAYER", &th, "AcDbLayerTableRecord");
        w.layers.insert(l.name.to_ascii_uppercase(), lh);
        w.s(2, &l.name);
        // 16 | 32: an xref's layer (`xref|name`), externally dependent and resolved.
        let xref = if crate::dxf_xref::dependent(&l.name) { 48 } else { 0 };
        w.i(70, i64::from(l.frozen) | if l.vp_freeze_new { 2 } else { 0 } | if l.locked { 4 } else { 0 } | xref);
        let aci = match l.color {
            Color::True(rgb) => i64::from(cadcraft_color::nearest_aci(rgb)),
            c => i64::from(c.to_aci()).clamp(1, 255),
        };
        w.i(62, if l.on { aci } else { -aci });
        if let Color::True(rgb) = l.color {
            w.i(420, i64::from(rgb.to_u32()));
        }
        w.s(6, &l.linetype);
        // Defpoints too, whatever its flag says: a DXF where it plots doesn't open.
        if !l.plot || cadcraft_doc::Layer::never_plots(&l.name) {
            w.i(290, 0);
        }
        w.i(370, i64::from(l.lineweight.to_dxf()));
        let normal = w.pstyles.get(&cadcraft_doc::NORMAL_STYLE.to_ascii_uppercase()).cloned();
        if let Some(h) = w.pstyles.get(&l.plot_style.trim().to_ascii_uppercase()).cloned().or(normal) {
            w.s(390, h);
        }
        if l.transparency > 0 {
            w.s(1001, dxf_ext::LAYER_TRANSPARENCY_APP);
            w.i(1071, dxf_ext::transparency_to_dxf(l.transparency));
        }
        if !l.description.is_empty() {
            // The first string is the layer standard's name, unused here.
            w.s(1001, dxf_ext::LAYER_DESCRIPTION_APP);
            w.s(1000, "");
            w.s(1000, dxf_ext::xdata_str(&l.description, bridge));
        }
    }
    w.s(0, "ENDTAB");
}

fn write_dimstyles(w: &mut W, d: &Drawing, cx: &mut Ctx, version: Version) {
    // DIMSTYLE
    let th = {
        let h = w.h();
        w.s(0, "TABLE");
        w.s(2, "DIMSTYLE");
        w.s(5, h.clone());
        w.s(330, "0");
        w.s(100, "AcDbSymbolTable");
        w.i(70, d.dim_styles.len() as i64);
        w.s(100, "AcDbDimStyleTable");
        w.i(71, 0);
        h
    };
    let current = d.dim_style(&d.header.str("DIMSTYLE", "Standard"));
    for s in &d.dim_styles {
        record_head(w, "DIMSTYLE", &th, "AcDbDimStyleTableRecord");
        w.s(2, &s.name);
        w.i(70, 0);
        let v = serde_json::to_value(s).unwrap_or_default();
        let defaults = serde_json::to_value(DimStyle::default()).unwrap_or_default();
        let mut newer = W {
            dwg_text: None,
            t: Vec::new(),
            next: 0,
            used: HashSet::new(),
            pstyles: HashMap::new(),
            layers: HashMap::new(),
            ucss: HashMap::new(),
            vport_ucs: Vec::new(),
            reactors: HashMap::new(),
            xdicts: HashMap::new(),
        };
        for (field, code, kind) in dxf_ext::DIM_CODES {
            let Some(enc) = v.get(*field).and_then(|x| cx.encode(*kind, x)) else { continue };
            // DIMPOST is written even when empty: a reader that defaults a missing one to "<>"
            // (the DWG bridge's) would otherwise give radius and diameter dimensions no "R" or
            // "Ø" in AutoCAD (#1053).
            if *code == dxf_ext::DIMPOST
                && let DimVal::Str(t) = &enc
                && t.is_empty()
            {
                w.s(*code, "");
                continue;
            }
            if !dxf_ext::NEWER_CODES.contains(code) {
                w.dimval(*code, enc, false);
                continue;
            }
            // Table groups where the file version has them, else xdata. DIMTFILL and DIMTFILLCLR
            // are written only when set, as other writers do, so a style without a text
            // background has a single 70 (its flags).
            if version >= dxf_ext::newer_since(*code) {
                if matches!(*code, 69 | 70) && v.get(*field) == defaults.get(*field) {
                    continue;
                }
                // The jog angle also goes in radians in the xdata, which CADCraft versions that
                // took group 50 as radians apply over the group, so they keep the angle (#4757).
                if matches!(enc, DimVal::Angle(_)) && v.get(*field) != defaults.get(*field) {
                    newer.i(1070, i64::from(*code));
                    newer.dimval(*code, enc.clone(), true);
                }
                w.dimval(*code, enc, false);
            } else if v.get(*field) != defaults.get(*field) {
                newer.i(1070, i64::from(*code));
                newer.dimval(*code, enc, true);
            }
        }
        if !s.arrow_block1.trim().is_empty() || !s.arrow_block2.trim().is_empty() {
            w.i(dxf_ext::DIMSAH, 1);
        }
        if s.annotative {
            annotative_xdata(w);
        }
        let mut colors = v.as_object().map(dxf_ext::true_colors_xdata).unwrap_or_default();
        if current.is_some_and(|c| std::ptr::eq(c, s)) {
            colors.extend(dxf_ext::set_dim_colors_xdata(d, s));
        }
        if !newer.t.is_empty() || !colors.is_empty() {
            w.s(1001, dxf_ext::APP);
        }
        if !newer.t.is_empty() {
            w.s(1000, dxf_ext::DIMVARS_LIST);
            w.s(1002, "{");
            w.xdata(newer.t);
            w.s(1002, "}");
        }
        w.xdata(colors);
    }
    w.s(0, "ENDTAB");
}

fn write_header(w: &mut W, d: &Drawing, version: Version, bridge: bool, arrows: &HashMap<String, String>) -> usize {
    w.s(0, "SECTION");
    w.s(2, "HEADER");
    w.s(9, "$ACADVER");
    w.s(1, version.code());
    w.s(9, "$DWGCODEPAGE");
    w.s(3, code_page(d, version));
    let ext = d.extents(&Space::Model);
    if !ext.is_empty() {
        w.s(9, "$EXTMIN");
        w.p(10, ext.min.to3(0.0));
        w.s(9, "$EXTMAX");
        w.p(10, ext.max.to3(0.0));
    }
    header_vars(w, d, version, bridge, arrows);
    let seed_pos = w.t.len();
    w.s(9, "$HANDSEED");
    w.s(5, "0");
    w.s(0, "ENDSEC");

    seed_pos
}

/// The application a CLASS record (group 3) names when no application of its own registers the type.
pub(crate) const GENERIC_APPLICATION: &str = "ObjectDBX Classes";

/// The application that registers the class `name`, as the pinned DWG class table lists it. `None`
/// for a class that names [`GENERIC_APPLICATION`], and in the DWG bridge's text, where every new
/// record does.
pub(crate) fn class_application(name: &str, bridge: bool) -> Option<&'static str> {
    if bridge {
        return None;
    }
    match name {
        // The Imaging Support Module.
        "IMAGE" | "IMAGEDEF" | "IMAGEDEF_REACTOR" | "RASTERVARIABLES" => Some("ISM"),
        "MULTILEADER" => Some("ACDB_MLEADER_CLASS"),
        "MLEADERSTYLE" => Some("ACDB_MLEADERSTYLE_CLASS"),
        "WIPEOUT" | "WIPEOUTVARIABLES" => Some("WipeOut|ACAD Express Tool|www.autodesk.com"),
        _ => None,
    }
}

fn write_classes(w: &mut W, d: &Drawing, cx: &Ctx, every: &[&Entity], wipeout_vars: bool) {
    w.s(0, "SECTION");
    w.s(2, "CLASSES");
    let mut classes = vec![
        ("TABLESTYLE", "AcDbTableStyle", 4095, false),
        ("MLEADERSTYLE", "AcDbMLeaderStyle", 4095, false),
        ("ACDBDICTIONARYWDFLT", "AcDbDictionaryWithDefault", 0, false),
        ("ACDBPLACEHOLDER", "AcDbPlaceHolder", 0, false),
    ];
    if !cx.tables.is_empty() {
        classes.push(("ACAD_TABLE", "AcDbTable", 1025, true));
    }
    if every.iter().any(|e| matches!(e.kind, EntityKind::Helix(_))) {
        classes.push(("HELIX", "AcDbHelix", 4095, true));
    }
    if !cx.assoc.is_empty() {
        classes.push(("DIMASSOC", "AcDbDimAssoc", 0, false));
    }
    if cx.native_mleader() && every.iter().any(|e| matches!(e.kind, EntityKind::MLeader(_))) {
        classes.push(("MULTILEADER", "AcDbMLeader", 1025, true));
    }
    if every.iter().any(|e| matches!(e.kind, EntityKind::Wipeout(_))) {
        classes.push(("WIPEOUT", "AcDbWipeout", 127, true));
    }
    if wipeout_vars {
        classes.push(("WIPEOUTVARIABLES", "AcDbWipeoutVariables", 0, false));
    }
    if !cx.images.is_empty() {
        classes.push(("IMAGE", "AcDbRasterImage", 127, true));
        classes.push(("IMAGEDEF", "AcDbRasterImageDef", 0, false));
        classes.push(("IMAGEDEF_REACTOR", "AcDbRasterImageDefReactor", 1, false));
    }
    if cx.images.vars.is_some() {
        classes.push(("RASTERVARIABLES", "AcDbRasterVariables", 0, false));
    }
    classes.push(("SCALE", "AcDbScale", 0, false));
    // Named page setups need their class (a file's own CLASS record for it is written in its
    // place, see `dxf_raw::finish`).
    if !d.page_setups.is_empty() {
        classes.push(("PLOTSETTINGS", "AcDbPlotSettings", 0, false));
    }
    for (dxf_name, cpp) in cx.anno.classes(d) {
        classes.push((dxf_name, cpp, 1153, false));
    }
    for (dxf_name, cpp, proxy, is_entity) in classes {
        w.s(0, "CLASS");
        w.s(1, dxf_name);
        w.s(2, cpp);
        w.s(3, class_application(dxf_name, cx.bridge).unwrap_or(GENERIC_APPLICATION));
        w.i(90, proxy);
        w.i(280, 0);
        w.i(281, i64::from(is_entity));
    }
    w.s(0, "ENDSEC");
}

fn write_entities(w: &mut W, d: &Drawing, ms_br: &str, ps_brs: &[(String, String, &Layout)], cx: &Ctx) {
    w.s(0, "SECTION");
    w.s(2, "ENTITIES");
    for e in d.model.iter() {
        entity(w, d, e, ms_br, false, cx);
    }
    if let Some((_, h, l)) = ps_brs.first() {
        for e in sheet_first(l) {
            entity(w, d, e, h, true, cx);
        }
    }
    w.s(0, "ENDSEC");
}

struct LayoutWriteContext<'a> {
    drawing: &'a Drawing,
    dictionary: &'a str,
    /// The drawing's UCSs by name, for each layout's named UCS.
    ucs_names: &'a dxf_ext::UcsNames<'a>,
}

struct LayoutWriteData<'a> {
    handle: &'a str,
    name: &'a str,
    tab: i64,
    block_record: &'a str,
    flags: i64,
    page: &'a PageSetup,
    view: Option<(Vec2, f64)>,
    /// The layout's current UCS (none for model space, whose UCS is in the header).
    ucs: Option<&'a Ucs>,
    /// The layout's limits as read (`None`: the default 0,0 to 12,9).
    limits: Option<(Vec2, Vec2)>,
    /// Whether this is the Model layout (block record *Model_Space).
    model: bool,
}

/// The plot layout flags (AcDbPlotSettings group 70) for `page`. The bits CADCraft models come
/// from the page: 2 display plot styles, 4 centred, 128 lineweights, and 16 standard scale where
/// the scale decides it (scaled to fit: set; a custom scale: clear). The rest are kept as the file
/// had them (#3227); a page CADCraft made gets 512 (plot paper space last) and 32 (plot with plot
/// styles), and 16 when its scale is standard. 1024 ("ModelType", DXF Reference, PLOTSETTINGS
/// group 70) follows the layout: set for the Model layout, cleared for a paper-space layout even
/// when the file had it, since it would mark that layout as model space. A standard scale the
/// page keeps (`file_standard`: group 75 written with its code) sets 16 too, so the code reads
/// back: a named setup can keep another object's standard scale over its own flags.
fn plot_layout_flags(page: &PageSetup, standard: bool, file_standard: bool, model: bool) -> i64 {
    const MODELED: i64 = 2 | 4 | 128;
    const STANDARD_SCALE: i64 = 16;
    const MODEL_TYPE: i64 = 1024;
    let kept = match page.file_plot_flags {
        Some(f) if page.scale_to_fit || file_standard => (f & !MODELED) | STANDARD_SCALE,
        Some(f) if !standard => f & !MODELED & !STANDARD_SCALE,
        Some(f) => f & !MODELED,
        None => 512 | 32 | if standard { STANDARD_SCALE } else { 0 },
    };
    let kept = if model { kept | MODEL_TYPE } else { kept & !MODEL_TYPE };
    kept | if page.lineweights { 128 } else { 0 } | if page.center { 4 } else { 0 } | if page.show_plot_styles { 2 } else { 0 }
}

/// A LAYOUT object's own flags (group 70 after AcDbLayout; DXF Reference, LAYOUT: 1 is the
/// layout's PSLTSCALE and 2 its LIMCHECK, each the value while it is current): the bits the file
/// had, else the drawing's PSLTSCALE, which CADCraft draws every layout with, and LIMCHECK off, as
/// CADCraft has no limits check. Other bits have no meaning in the Reference and are not written.
fn layout_flags(d: &Drawing, kept: Option<i64>) -> i64 {
    const PSLTSCALE: i64 = 1;
    const LIMCHECK: i64 = 2;
    kept.unwrap_or_else(|| if d.header.i64("PSLTSCALE", 1) != 0 { PSLTSCALE } else { 0 }) & (PSLTSCALE | LIMCHECK)
}

fn layout_obj(w: &mut W, context: LayoutWriteContext<'_>, data: LayoutWriteData<'_>) {
    let d = context.drawing;
    let layout_dict = context.dictionary;
    let h = data.handle;
    let page = data.page;
    let view = data.view;
    w.s(0, "LAYOUT");
    w.s(5, h);
    w.s(330, layout_dict.to_string());
    w.s(100, "AcDbPlotSettings");
    write_plot_settings(w, d, page, data.model, None);
    write_layout_data(w, d, context.ucs_names, data, view);
}

/// The AcDbPlotSettings groups of `page`. `name` is a named page setup's name (group 1, "Page
/// Setup name"), always written as the model has it; `None` for a layout, which writes the name
/// its file had, else none.
fn write_plot_settings(w: &mut W, d: &Drawing, page: &PageSetup, model: bool, name: Option<&str>) {
    let start = w.t.len();
    // Plot scale: a standard scale when fitting or 1:1, otherwise custom (142 paper units
    // per 143 drawing units).
    let scale = if page.scale_to_fit && page.fit_scale_pending {
        1.0
    } else if page.scale.is_finite() && page.scale > 0.0 {
        page.scale
    } else {
        1.0
    };
    // The file's standard scale (such as 1:50) while the scale is still the one read with it.
    let file_standard = page.file_standard_scale.filter(|&kept| file_standard_fits(page, kept)).map(|(code, _)| code);
    let standard = page.scale_to_fit || scale == 1.0 || file_standard.is_some();
    let plot_flags = plot_layout_flags(page, standard, file_standard.is_some(), model);
    let plot_type = match page.plot_area.as_str() {
        "display" => 0,
        "extents" => 1,
        "limits" => 2,
        "view" => 3,
        "window" => 4,
        _ => 5,
    };
    w.s(1, name.unwrap_or(""));
    let device = page.device.trim();
    w.s(2, if device.is_empty() || device.eq_ignore_ascii_case("None") { "none_device" } else { device });
    w.s(4, page.paper.replace(' ', "_"));
    w.s(6, "");
    let (paper_w, paper_h, rotation) = cadcraft_render::paper::plot_paper(page);
    // The page has the margins on the sheet as it lies, the file on the unturned media.
    let mut margins = page.margins_mm;
    margins.rotate_left(rotation.clamp(0, 3) as usize);
    for (c, v) in [
        (40, margins[0]),
        (41, margins[1]),
        (42, margins[2]),
        (43, margins[3]),
        (44, paper_w),
        (45, paper_h),
        (46, page.plot_offset[0]),
        (47, page.plot_offset[1]),
        (48, page.plot_window[0]),
        (49, page.plot_window[1]),
        (140, page.plot_window[2]),
        (141, page.plot_window[3]),
        (142, scale),
        (143, 1.0),
    ] {
        w.f(c, v);
    }
    w.i(70, plot_flags);
    // Plot paper units: 1 millimetres, 0 inches (#1058).
    w.i(72, i64::from(cadcraft_render::paper::page_unit_mm(d, page) == 1.0));
    w.i(73, rotation);
    w.i(74, plot_type);
    w.s(7, &page.plot_style_table);
    w.i(75, if page.scale_to_fit { 0 } else { file_standard.unwrap_or(16) });
    w.f(147, scale);
    // The paper image origin the file had (#2109), else 0,0.
    let origin = page.image_origin.filter(|o| o.is_finite()).unwrap_or(Vec2::ZERO);
    w.f(148, origin.x);
    w.f(149, origin.y);
    if let Some(kept) = &page.file_plot_settings {
        let current = w.t.split_off(start);
        write_plot_settings(w, d, &kept.page, model, name);
        let baseline = w.t.split_off(start);
        // A changed effective scale must replace the saved numerator and denominator together.
        let scale_changed = current.iter().find(|tag| tag.code == 142) != baseline.iter().find(|tag| tag.code == 142);
        // A named setup read without plot flags (group 70) gets them when it is written again, so
        // its Model kind is kept.
        let no_flags = name.is_some() && !kept.tags.iter().any(|tag| tag.code == 70);
        // Group 75 means something only next to the standard scale flag (16) of the group 70
        // written with it: 0 scaled to fit, 1-32 a standard scale (as `dxf_read::objects`
        // takes them). The kept 75 is written back only while it reads, next to that flag, as the
        // page has it; otherwise (a flag the file had off or lacked, a code the reader doesn't
        // take) the generated one is.
        let flag = |groups: &[Tag]| groups.iter().find(|tag| tag.code == 70).map(|tag| tag.i64() & 16 != 0);
        let (now, before) = (flag(&current).unwrap_or(false), flag(&baseline).unwrap_or(false));
        // Bit 16 of the written 70: the generated one where it changed, else the file's (see
        // the group 70 mask below). Without a kept 70, a 70 is written only for a named setup or
        // where the generated one changed; with none written, readers see no flag.
        let generated = |groups: &[Tag]| groups.iter().find(|tag| tag.code == 70).map(Tag::i64);
        let written = match flag(&kept.tags) {
            Some(file) if now == before => file,
            Some(_) => now,
            None => now && (no_flags || generated(&current) != generated(&baseline)),
        };
        let kept_75 = kept.tags.iter().find(|tag| tag.code == 75).map(Tag::i64).filter(|_| written);
        let stale_75 = (kept_75 == Some(0), kept_75.filter(|c| (1..=32).contains(c))) != (page.scale_to_fit, file_standard);
        let differs = |code| current.iter().find(|tag| tag.code == code) != baseline.iter().find(|tag| tag.code == code);
        // The margins are written for the generated rotation. Where the file's own was read as
        // another one (it had no paper size to go with it), a change to either writes the margins,
        // paper size and rotation together; kept in part, they would turn the margins wrongly.
        let rotation = |groups: &[Tag]| groups.iter().find(|tag| tag.code == 73).map(Tag::i64);
        let file_rotation = rotation(&kept.tags);
        let read_rotation = file_rotation.filter(|r| (0..=3).contains(r)).unwrap_or(0);
        let new_turn = rotation(&baseline) != Some(read_rotation)
            && (file_rotation.is_some_and(|r| r != read_rotation) || [40, 41, 42, 43, 73].into_iter().any(differs));
        let changed = |code| {
            (code == 1 && name.is_some())
                || (matches!(code, 40..=45 | 73) && new_turn)
                || (code == 70 && no_flags)
                || (code == 75 && stale_75)
                || (matches!(code, 142 | 143 | 147) && scale_changed)
                // The offset is read as a pair: a bad pair reads as 0,0, so a changed value that
                // equals a zero it was read as would otherwise count as unchanged.
                || (matches!(code, 46 | 47) && page.plot_offset != kept.page.plot_offset)
                || (code == 72
                    && (page.paper_mm != kept.page.paper_mm
                        || (page.paper_mm.is_none()
                            && kept
                                .tags
                                .iter()
                                .find(|tag| tag.code == 72)
                                .zip(current.iter().find(|tag| tag.code == 72))
                                .is_some_and(|(old, now)| matches!(old.i64(), 0 | 1) && old.i64() != now.i64()))))
                || differs(code)
        };
        // A group 70 written without a kept one (a named setup's, or any changed one) goes where
        // the written order has it: before the first kept group that comes after it there.
        let after_flags: HashSet<i32> = current.iter().skip_while(|tag| tag.code != 70).skip(1).map(|tag| tag.code).collect();
        let mut flags_due = !kept.tags.iter().any(|tag| tag.code == 70) && changed(70);
        for tag in &kept.tags {
            if flags_due && after_flags.contains(&tag.code) {
                w.t.extend(current.iter().filter(|new| new.code == 70).cloned());
                flags_due = false;
            }
            if changed(tag.code) || (tag.code == 73 && !(0..=3).contains(&tag.i64())) {
                if tag.code == 70
                    && let Some((now, before)) = current.iter().find(|tag| tag.code == 70).zip(baseline.iter().find(|tag| tag.code == 70))
                {
                    let mask = (now.i64() ^ before.i64()) | 1024;
                    w.i(70, (tag.i64() & !mask) | (now.i64() & mask));
                    continue;
                }
                w.t.extend(current.iter().filter(|new| new.code == tag.code).cloned());
            } else if tag.code == 70 {
                w.i(70, if model { tag.i64() | 1024 } else { tag.i64() & !1024 });
            } else {
                w.t.push(tag.clone());
            }
        }
        w.t.extend(
            current
                .iter()
                .filter(|tag| changed(tag.code) && !kept.tags.iter().any(|old| old.code == tag.code) && (tag.code != 70 || flags_due))
                .cloned(),
        );
    }
}

fn write_layout_data(w: &mut W, d: &Drawing, ucs_names: &dxf_ext::UcsNames<'_>, data: LayoutWriteData<'_>, view: Option<(Vec2, f64)>) {
    let name = data.name;
    let tab = data.tab;
    let flags = data.flags;
    let brh = data.block_record;
    let page = data.page;
    w.s(100, "AcDbLayout");
    w.s(1, name);
    w.i(70, flags);
    w.i(71, tab);
    // The layout's limits as the file had them (#2109), else 0,0 to 12,9.
    let (lo, hi) = data.limits.filter(|(a, b)| a.is_finite() && b.is_finite()).unwrap_or((Vec2::ZERO, Vec2::new(12.0, 9.0)));
    w.p2(10, lo);
    w.p2(11, hi);
    w.p(12, Vec3::ZERO);
    w.p(14, Vec3::ZERO);
    w.p(15, Vec3::ZERO);
    // The layout's current UCS: origin, X and Y axes, orthographic type, then (after the
    // block record) the named UCS it is.
    // Usable by the rule the reader applies, so what is written reads back.
    let u = data.ucs.filter(|u| u.origin.is_finite() && dxf_ext::usable_axes(u.x_axis, u.y_axis));
    w.f(146, 0.0);
    w.p(13, u.map_or(Vec3::ZERO, |u| u.origin));
    w.p(16, u.map_or(Vec3::new(1.0, 0.0, 0.0), |u| u.x_axis));
    w.p(17, u.map_or(Vec3::new(0.0, 1.0, 0.0), |u| u.y_axis));
    w.i(76, 0);
    w.s(330, brh);
    // The named UCS it is, only while its frame is still that record's (as for model space).
    let named = u.and_then(|u| ucs_names.named(&u.name, u.origin, u.x_axis, u.y_axis));
    if let Some(h) = named.and_then(|u| w.ucss.get(&u.name.to_ascii_uppercase())).cloned() {
        w.s(345, h);
    }
    // CADCraft xdata: the saved paper-space view (centre, height), and the layout's paper units.
    // Group 72 cannot carry the choice on its own: 0 means inches, but it is also what earlier
    // CADCraft versions wrote for a layout that follows MEASUREMENT, and 1 is what a layout that
    // inherits a metric MEASUREMENT writes too. PSUNITS keeps the three states apart: 0 inches,
    // 1 millimetres, 2 follows MEASUREMENT (#3249).
    let view = view.filter(|(c, v)| c.x.is_finite() && c.y.is_finite() && v.is_finite());
    let unit_marker = match page.paper_mm {
        Some(false) => Some(0),
        Some(true) => Some(1),
        // An inherited imperial layout writes group 72 = 0, which already reads back as
        // inherited; only group 72 = 1 is ambiguous and needs the marker.
        None if cadcraft_render::paper::page_unit_mm(d, page) == 1.0 => Some(2),
        None => None,
    };
    let pending_scale = pending_fit_scale(page);
    if view.is_some() || unit_marker.is_some() || pending_scale.is_some() {
        w.s(1001, dxf_ext::APP);
        if let Some((c, height)) = view {
            w.s(1000, "PSVIEW");
            w.s(1002, "{");
            w.p(1010, c.to3(0.0));
            w.f(1040, height);
            w.s(1002, "}");
        }
        if let Some(units) = unit_marker {
            w.s(1000, "PSUNITS");
            w.s(1002, "{");
            w.i(1070, units);
            w.s(1002, "}");
        }
        if let Some(scale) = pending_scale {
            w.s(1000, "PSFITSCALE");
            w.s(1002, "{");
            w.f(1040, scale);
            w.s(1002, "}");
        }
    }
}

struct ObjectWritePlan<'a> {
    d: &'a Drawing,
    cx: &'a Ctx,
    root_dict: &'a String,
    group_dict: &'a String,
    layout_dict: &'a String,
    table_style_dict: &'a String,
    pstyle_dict: &'a String,
    scale_dict: &'a String,
    /// The WIPEOUTVARIABLES object's handle and its frame flag (0 or 1), when the drawing sets WIPEOUTFRAME.
    wipeout_vars: Option<(&'a String, i64)>,
    model_layout: &'a String,
    ms_br: &'a String,
    ps_brs: &'a [(String, String, &'a Layout)],
    layout_handles: &'a [String],
    xrecords: &'a [(String, String, Vec<String>)],
    scales: &'a [(&'a cadcraft_doc::AnnoScale, String)],
    pstyles: &'a [(String, String)],
    table_styles: &'a [TableStyle],
    mleader_styles: &'a [MLeaderStyle],
    ltype_handles: &'a HashMap<String, String>,
}

fn write_layout_objects(w: &mut W, plan: &ObjectWritePlan<'_>) {
    let d = plan.d;
    let root_dict = plan.root_dict;
    let layout_dict = plan.layout_dict;
    let model_layout = plan.model_layout;
    let ms_br = plan.ms_br;
    let ps_brs = plan.ps_brs;
    let layout_handles = plan.layout_handles;
    let ucs_names = dxf_ext::UcsNames::new(&d.ucss);
    w.s(0, "DICTIONARY");
    w.s(5, layout_dict.clone());
    w.s(330, root_dict.clone());
    w.s(100, "AcDbDictionary");
    w.i(281, 1);
    w.s(3, "Model");
    w.s(350, model_layout.clone());
    for (i, (_, _, l)) in ps_brs.iter().enumerate() {
        w.s(3, &l.name);
        w.s(350, layout_handles.get(i).cloned().unwrap_or_default());
    }
    // A new drawing has no saved Model page setup: write the drawing extents fitted to the
    // paper (plot type 1, scaled to fit), as PLOT does. The default page's "layout" area is
    // plot type 5, "Layout information" (DXF Reference, PLOTSETTINGS group 74), which means
    // nothing for model space: another program's Plot dialog then shows no plot area or scale.
    let model_page = PageSetup { plot_area: "extents".into(), scale_to_fit: true, ..PageSetup::default() };
    layout_obj(
        w,
        LayoutWriteContext { drawing: d, dictionary: layout_dict, ucs_names: &ucs_names },
        LayoutWriteData {
            handle: model_layout,
            name: "Model",
            tab: 0,
            block_record: ms_br,
            flags: layout_flags(d, d.model_layout_flags),
            page: d.model_page.as_ref().unwrap_or(&model_page),
            view: None,
            ucs: None,
            limits: None,
            model: true,
        },
    );
    for (i, (_, brh, l)) in ps_brs.iter().enumerate() {
        let h = layout_handles.get(i).cloned().unwrap_or_default();
        layout_obj(
            w,
            LayoutWriteContext { drawing: d, dictionary: layout_dict, ucs_names: &ucs_names },
            LayoutWriteData {
                handle: &h,
                name: &l.name,
                tab: i64::from(l.tab_order.max(1)),
                block_record: brh,
                flags: layout_flags(d, l.flags),
                page: &l.page,
                view: l.view,
                ucs: l.ucs.as_ref(),
                // Preserve imported limits, but persist the displayed scaled sheet for layouts
                // created in CADCraft so a later read does not replace it with default limits.
                limits: l.limits.or_else(|| {
                    if l.page.scale == 1.0 {
                        None
                    } else {
                        cadcraft_render::layout_sheet(d, &l.name).map(|sheet| (sheet.bounds().min, sheet.bounds().max))
                    }
                }),
                model: false,
            },
        );
    }
}

fn write_root_group_objects(
    w: &mut W,
    plan: &ObjectWritePlan<'_>,
    groups: &[(&Group, String)],
    group_owner: &str,
    written: &std::collections::HashSet<String>,
    mleader_dict: &str,
    page_setup_dict: Option<&str>,
) {
    let cx = plan.cx;
    let root_dict = plan.root_dict;
    let group_dict = plan.group_dict;
    let layout_dict = plan.layout_dict;
    let table_style_dict = plan.table_style_dict;
    let pstyle_dict = plan.pstyle_dict;
    let scale_dict = plan.scale_dict;
    let xrecords = plan.xrecords;
    let wipeout_vars = plan.wipeout_vars;
    w.s(0, "SECTION");
    w.s(2, "OBJECTS");
    w.s(0, "DICTIONARY");
    w.s(5, root_dict.clone());
    w.s(330, "0");
    w.s(100, "AcDbDictionary");
    w.i(281, 1);
    w.s(3, "ACAD_GROUP");
    w.s(350, group_dict.clone());
    if !cx.images.is_empty() {
        w.s(3, "ACAD_IMAGE_DICT");
        w.s(350, cx.images.dict.clone());
    }
    if let Some((handle, _)) = &cx.images.vars {
        w.s(3, "ACAD_IMAGE_VARS");
        w.s(350, handle);
    }
    w.s(3, "ACAD_LAYOUT");
    w.s(350, layout_dict.clone());
    w.s(3, "ACAD_MLEADERSTYLE");
    w.s(350, mleader_dict.to_string());
    w.s(3, "ACAD_MLINESTYLE");
    w.s(350, cx.mlines.dict.clone());
    if let Some(h) = page_setup_dict {
        w.s(3, dxf_ext::PLOT_SETTINGS_KEY);
        w.s(350, h);
    }
    w.s(3, dxf_ext::PLOT_STYLE_NAMES_KEY);
    w.s(350, pstyle_dict.clone());
    w.s(3, "ACAD_TABLESTYLE");
    w.s(350, table_style_dict.clone());
    for (key, h, _) in xrecords {
        w.s(3, key);
        w.s(350, h);
    }
    w.s(3, "ACAD_SCALELIST");
    w.s(350, scale_dict.clone());
    if let Some((h, _)) = wipeout_vars {
        w.s(3, "ACAD_WIPEOUT_VARS");
        w.s(350, h.clone());
    }
    w.s(0, "DICTIONARY");
    w.s(5, group_dict);
    w.s(330, root_dict.clone());
    w.s(100, "AcDbDictionary");
    w.i(281, 1);
    for (g, h) in groups {
        w.s(3, &g.name);
        w.s(350, h);
    }
    for (g, h) in groups {
        group_obj(w, g, h, group_owner, written);
    }
}

fn write_style_objects(w: &mut W, plan: &ObjectWritePlan<'_>, mleader_dict: &str, mleader_handles: &[String]) {
    let d = plan.d;
    let cx = plan.cx;
    let root_dict = plan.root_dict;
    let table_style_dict = plan.table_style_dict;
    let mleader_styles = plan.mleader_styles;
    let table_styles = plan.table_styles;
    let ltype_handles = plan.ltype_handles;
    // Multileader styles.
    w.s(0, "DICTIONARY");
    w.s(5, mleader_dict.to_string());
    w.s(330, root_dict.clone());
    w.s(100, "AcDbDictionary");
    w.i(281, 1);
    for (s, h) in mleader_styles.iter().zip(mleader_handles) {
        w.s(3, &s.name);
        w.s(350, h);
    }
    let byblock_ltype = ltype_handles.get("BYBLOCK").cloned();
    for (s, h) in mleader_styles.iter().zip(mleader_handles) {
        mleader_style_obj(w, s, h, mleader_dict, byblock_ltype.as_deref(), cx.style(&s.text_style));
    }
    // Multiline styles.
    w.t.extend(crate::dxf_mline::objects(&cx.mlines, root_dict));
    // Table styles.
    w.s(0, "DICTIONARY");
    w.s(5, table_style_dict.clone());
    w.s(330, root_dict.clone());
    w.s(100, "AcDbDictionary");
    w.i(281, 1);
    for (name, h) in &cx.table_styles {
        w.s(3, name);
        w.s(350, h);
    }
    for (s, (_, h)) in table_styles.iter().zip(&cx.table_styles) {
        table_style_obj(w, d, s, h, table_style_dict);
    }
}

fn write_named_objects(w: &mut W, plan: &ObjectWritePlan<'_>) {
    let root_dict = plan.root_dict;
    let pstyle_dict = plan.pstyle_dict;
    let xrecords = plan.xrecords;
    let pstyles = plan.pstyles;
    let scales = plan.scales;
    let scale_dict = plan.scale_dict;
    // Plot style names: a dictionary with a default (Normal) of placeholder objects.
    w.s(0, "ACDBDICTIONARYWDFLT");
    w.s(5, pstyle_dict.clone());
    w.group("ACAD_REACTORS", 330, &[root_dict]);
    w.s(330, root_dict.clone());
    w.s(100, "AcDbDictionary");
    w.i(281, 1);
    for (n, h) in pstyles {
        w.s(3, n);
        w.s(350, h);
    }
    w.s(100, "AcDbDictionaryWithDefault");
    w.s(340, pstyles.first().map(|(_, h)| h.clone()).unwrap_or_default());
    for (_, h) in pstyles {
        w.s(0, "ACDBPLACEHOLDER");
        w.s(5, h);
        w.group("ACAD_REACTORS", 330, &[pstyle_dict]);
        w.s(330, pstyle_dict.clone());
    }
    // Parametric constraints and parameters, saved layer states, plot style tables (CADCraft
    // data).
    for (_, h, chunks) in xrecords {
        w.s(0, "XRECORD");
        w.s(5, h);
        w.group("ACAD_REACTORS", 330, &[root_dict]);
        w.s(330, root_dict.clone());
        w.s(100, "AcDbXrecord");
        w.i(280, 1);
        for c in chunks {
            w.s(1, c.clone());
        }
    }
    scale_list(w, scales, scale_dict, root_dict);
    // The wipeout frame flag (#3440): 0 no frame, 1 display frame.
    if let Some((h, frame)) = plan.wipeout_vars {
        w.s(0, "WIPEOUTVARIABLES");
        w.s(5, h.clone());
        w.group("ACAD_REACTORS", 330, &[root_dict]);
        w.s(330, root_dict.clone());
        w.s(100, "AcDbWipeoutVariables");
        w.i(70, frame);
    }
}

/// Handles for the `ACAD_PLOTSETTINGS` dictionary and each named page setup written in it; `None`
/// when the drawing has none, or when it keeps the dictionary its file had: that one is written
/// back with the kept objects ([`page_setups_foreign`]).
fn page_setup_handles<'a>(w: &mut W, d: &'a Drawing) -> Option<(String, Vec<(&'a NamedPageSetup, String)>)> {
    if d.page_setups.is_empty() || kept_page_setup_dictionary(d).is_some() {
        return None;
    }
    let dict = w.h();
    Some((dict, d.page_setups.iter().map(|s| (s, w.h())).collect()))
}

/// The index in [`Foreign::objects`] of the `ACAD_PLOTSETTINGS` dictionary the file had, when
/// it is kept: the one the named page setups were read from, else the one the named object
/// dictionary keeps under that key.
fn kept_page_setup_dictionary(d: &Drawing) -> Option<usize> {
    let f = d.foreign.as_ref();
    let dictionary = |h: Handle| {
        f.objects.iter().position(|o| o.handle == h && matches!(o.kind.to_ascii_uppercase().as_str(), "DICTIONARY" | "ACDBDICTIONARYWDFLT"))
    };
    d.file_page_setups.as_ref().and_then(|r| dictionary(r.dictionary)).or_else(|| {
        let (_, h) = f.dictionary.iter().find(|(k, _)| k.eq_ignore_ascii_case(dxf_ext::PLOT_SETTINGS_KEY))?;
        dictionary(*h)
    })
}

/// The AcDbPlotSettings groups of a named page setup, as kept groups.
fn plot_settings_groups(d: &Drawing, s: &NamedPageSetup, page: &PageSetup, name: Option<&str>) -> Vec<RawTag> {
    let mut w = W {
        dwg_text: None,
        t: Vec::new(),
        next: 0,
        used: HashSet::new(),
        pstyles: HashMap::new(),
        layers: HashMap::new(),
        ucss: HashMap::new(),
        vport_ucs: Vec::new(),
        reactors: HashMap::new(),
        xdicts: HashMap::new(),
    };
    write_plot_settings(&mut w, d, page, s.model, name);
    w.t.iter().map(|t| RawTag { code: t.code, value: t.str() }).collect()
}

/// Whether a named page setup is as its file had it (so its kept object is written back as read):
/// its name, kind and page compared with those it was read with.
fn page_setup_unchanged(s: &NamedPageSetup) -> bool {
    s.file.as_ref().is_some_and(|x| x.name == s.name && x.model == s.model && x.page == *named_page(s))
}

/// The page a named setup is written with: its page over the baselines of the object it was
/// read from, whatever page it was given since (such as another setup's, or a new one), so what
/// CADCraft doesn't model stays its own. The kept groups (`file_plot_settings`) and the plot flags
/// it doesn't model (`file_plot_flags`) are always the object's own. The paper size convention
/// (`file_paper`) and the standard scale (`file_standard_scale`) are the object's own while they
/// still describe the page, else the page's (which the writer then uses only if they describe it).
/// A setup made in CADCraft has no object of its own: it is written with its page as given (a copy
/// of another setup's page brings that setup's baselines).
fn named_page(s: &NamedPageSetup) -> std::borrow::Cow<'_, PageSetup> {
    let Some(x) = &s.file else { return std::borrow::Cow::Borrowed(&s.page) };
    let (page, own) = (&s.page, &x.page);
    let file_paper = own.file_paper.and_then(|kept| cadcraft_render::paper::file_paper_for_page(page, kept)).or(page.file_paper);
    let file_standard_scale = own.file_standard_scale.filter(|&kept| file_standard_fits(page, kept)).or(page.file_standard_scale);
    if page.file_plot_settings == own.file_plot_settings
        && page.file_plot_flags == own.file_plot_flags
        && page.file_paper == file_paper
        && page.file_standard_scale == file_standard_scale
    {
        return std::borrow::Cow::Borrowed(page);
    }
    std::borrow::Cow::Owned(PageSetup {
        file_plot_settings: own.file_plot_settings.clone(),
        file_plot_flags: own.file_plot_flags,
        file_paper,
        file_standard_scale,
        ..page.clone()
    })
}

/// The CADCraft paper-unit marker (PSUNITS xdata: 0 inches, 1 millimetres, 2 follows
/// MEASUREMENT) a named setup written with plot paper units `units` (group 72) needs, as the
/// reader takes it (`dxf_read::objects::page_setup`): without a marker, 1 reads as millimetres
/// and anything else as following MEASUREMENT. So explicit inches always need one, millimetres
/// only when group 72 is not 1 (kept as the file had it), and following MEASUREMENT only when it
/// is 1.
fn named_unit_marker(page: &PageSetup, units: Option<i64>) -> Option<i64> {
    match page.paper_mm {
        Some(false) => Some(0),
        Some(true) if units != Some(1) => Some(1),
        None if units == Some(1) => Some(2),
        _ => None,
    }
}

/// The retained custom scale to persist in `PSFITSCALE` xdata while fit is pending.
fn pending_fit_scale(page: &PageSetup) -> Option<f64> {
    (page.scale_to_fit && page.fit_scale_pending && page.scale.is_finite() && page.scale > 0.0).then_some(page.scale)
}

/// The plot paper units (group 72) among written AcDbPlotSettings groups.
fn written_units(groups: &[RawTag]) -> Option<i64> {
    groups.iter().find(|t| t.code == 72).and_then(|t| t.value.trim().parse().ok())
}

/// `xdata` (kept groups from a 1001 on) with CADCraft's paper-unit marker and pending-fit scale
/// updated: any prior `PSUNITS`/`PSFITSCALE` lists are removed, new ones go at the end of
/// CADCraft's xdata (adding a CADCraft block when there is none), and a CADCraft block left empty
/// is dropped. Other applications' xdata stays as it is.
fn with_named_xdata(xdata: &[RawTag], marker: Option<i64>, pending_scale: Option<f64>) -> Vec<RawTag> {
    let ours = |t: &RawTag| t.code == 1001 && t.value.trim().eq_ignore_ascii_case(dxf_ext::APP);
    let has_new = marker.is_some() || pending_scale.is_some();
    // Blocks: each from a 1001 to the next.
    let mut blocks: Vec<Vec<RawTag>> = Vec::new();
    for t in xdata {
        if t.code == 1001 || blocks.is_empty() {
            blocks.push(Vec::new());
        }
        if let Some(b) = blocks.last_mut() {
            b.push(t.clone());
        }
    }
    let mut placed = false;
    let mut out = Vec::with_capacity(xdata.len() + 10);
    for block in blocks {
        if !block.first().is_some_and(ours) {
            out.extend(block);
            continue;
        }
        // The block without its PSUNITS/PSFITSCALE lists, as the reader finds them (text kept as it was).
        let mut body: Vec<Tag> = block[1..].iter().map(|t| Tag::s(t.code, t.value.clone())).collect();
        dxf_ext::remove_xdata_lists(&mut body, "PSUNITS");
        dxf_ext::remove_xdata_lists(&mut body, "PSFITSCALE");
        let mut kept = vec![block[0].clone()];
        kept.extend(body.iter().map(|t| RawTag { code: t.code, value: t.str() }));
        if !placed && has_new {
            if let Some(m) = marker {
                kept.extend(unit_marker_groups(m));
            }
            if let Some(s) = pending_scale {
                kept.extend(fit_scale_groups(s));
            }
            placed = true;
        }
        if kept.len() > 1 {
            out.extend(kept);
        }
    }
    if !placed && has_new {
        out.push(RawTag { code: 1001, value: dxf_ext::APP.into() });
        if let Some(m) = marker {
            out.extend(unit_marker_groups(m));
        }
        if let Some(s) = pending_scale {
            out.extend(fit_scale_groups(s));
        }
    }
    out
}

/// The PSUNITS list of CADCraft's xdata.
fn unit_marker_groups(marker: i64) -> [RawTag; 4] {
    [
        RawTag { code: 1000, value: "PSUNITS".into() },
        RawTag { code: 1002, value: "{".into() },
        RawTag { code: 1070, value: marker.to_string() },
        RawTag { code: 1002, value: "}".into() },
    ]
}

/// The PSFITSCALE list of CADCraft's xdata.
fn fit_scale_groups(scale: f64) -> [RawTag; 4] {
    [
        RawTag { code: 1000, value: "PSFITSCALE".into() },
        RawTag { code: 1002, value: "{".into() },
        RawTag { code: 1040, value: Tag::f(1040, scale).str() },
        RawTag { code: 1002, value: "}".into() },
    ]
}

/// The drawing's kept data with its named page setups put into the `ACAD_PLOTSETTINGS`
/// dictionary its file had, or `None` when they are still as read (the kept objects are then
/// written back untouched).
///
/// The kept dictionary and objects stay, with their xdata, extension dictionaries and reactors:
/// a changed setup gets its AcDbPlotSettings groups written again from the model (the groups
/// CADCraft doesn't model as read), a renamed one its dictionary key and page setup name (group
/// 1), a setup made in CADCraft a new object, and the object of a setup no longer in the drawing
/// is left out with what it owns. Entries of the dictionary that aren't its PLOTSETTINGS objects
/// stay as they are.
pub(crate) fn page_setups_foreign(d: &Drawing) -> Option<Foreign> {
    let f = d.foreign.as_ref();
    let di = kept_page_setup_dictionary(d)?;
    let dict = f.objects.get(di)?.handle;
    // The PLOTSETTINGS objects the setups were read from, by handle (when read from this
    // dictionary). Any other object stays as read.
    let mut kept: HashMap<Handle, usize> = HashMap::new();
    for (i, o) in f.objects.iter().enumerate() {
        if o.kind.eq_ignore_ascii_case("PLOTSETTINGS") {
            kept.entry(o.handle).or_insert(i);
        }
    }
    let ours: HashMap<Handle, usize> =
        d.file_page_setups.iter().filter(|r| r.dictionary == dict).flat_map(|r| &r.objects).filter_map(|h| Some((*h, *kept.get(h)?))).collect();
    let read: HashSet<Handle> = d.file_page_setups.iter().filter(|r| r.dictionary == dict).flat_map(|r| r.objects.iter().copied()).collect();
    let dtags = &f.objects.get(di)?.tags;
    // The dictionary's entries, paired as the reader pairs them: (index of the key group, index of
    // the handle group, key, handle group code, handle).
    let mut all: Vec<(usize, usize, &str, i32, Option<Handle>)> = Vec::new();
    let mut name: Option<(usize, &str)> = None;
    for (i, t) in dtags.iter().enumerate() {
        match t.code {
            3 => name = Some((i, t.value.as_str())),
            350 | 360 => {
                if let Some((k, key)) = name.take() {
                    all.push((k, i, key, t.code, Handle::parse_hex(t.value.trim())));
                }
            }
            _ => {}
        }
    }
    // The first entry naming each of the setups' kept objects: (index of the key group, key, handle
    // group code, handle). An object listed again keeps its later entries as they are while it is
    // written.
    let mut listed: Vec<(usize, &str, i32, Handle)> = Vec::new();
    let mut seen = HashSet::new();
    for (k, _, key, code, h) in &all {
        if let Some(h) = h.filter(|h| ours.contains_key(h))
            && seen.insert(h)
        {
            listed.push((*k, key, *code, h));
        }
    }
    // A setup's object, unless an earlier setup (a copy) already writes it.
    let mut taken = HashSet::new();
    let objects: Vec<Option<Handle>> =
        d.page_setups.iter().map(|s| s.file.as_ref().map(|x| x.handle).filter(|h| ours.contains_key(h) && taken.insert(*h))).collect();
    // The key an entry is written with: the one it had while the setup keeps the name it was read
    // with (an object listed under several keys reads with one of them), else the setup's name.
    let keys: HashMap<Handle, (&str, i32)> = listed.iter().map(|(_, key, code, h)| (*h, (*key, *code))).collect();
    let key_of = |s: &NamedPageSetup, o: Option<Handle>| -> String {
        match o.and_then(|h| keys.get(&h)) {
            Some((key, _)) if s.file.as_ref().is_some_and(|x| x.name == s.name) => (*key).to_string(),
            _ => s.name.clone(),
        }
    };
    let same_entries = listed.len() == d.page_setups.len()
        && listed.iter().zip(&d.page_setups).zip(&objects).all(|(((_, key, _, h), s), o)| *o == Some(*h) && *key == key_of(s, *o));
    if same_entries && d.page_setups.iter().all(page_setup_unchanged) {
        return None;
    }
    let mut out = f.clone();
    // Handles for new objects: free ones, above every handle the drawing and its kept data hold
    // where there is room.
    let held = f.objects.iter().map(|o| o.handle.0).chain(f.targets.keys().map(|h| h.0)).chain(super::entity_handles(d));
    let used: HashSet<u64> = held.chain(super::file_handles(d)).collect();
    let mut next = used.iter().max().copied().unwrap_or(0);
    let mut fresh = || loop {
        next = next.wrapping_add(1);
        if next != 0 && !used.contains(&next) {
            return Handle(next);
        }
    };
    let mut entries: Vec<RawTag> = Vec::new();
    let mut added: Vec<ForeignObject> = Vec::new();
    for (s, o) in d.page_setups.iter().zip(&objects) {
        let handle = match o {
            Some(h) => {
                if !page_setup_unchanged(s) {
                    let i = ours[h];
                    let tags = &f.objects[i].tags;
                    let start = tags.iter().position(|t| t.code == 100 && t.value == "AcDbPlotSettings").map_or(tags.len(), |p| p + 1);
                    let end = tags.iter().position(|t| t.code == 1001).unwrap_or(tags.len()).max(start);
                    let page = named_page(s);
                    let groups = plot_settings_groups(d, s, &page, Some(&s.name));
                    let marker = named_unit_marker(&page, written_units(&groups));
                    let pending = pending_fit_scale(&page);
                    let mut new = tags[..start].to_vec();
                    new.extend(groups);
                    new.extend(with_named_xdata(&tags[end..], marker, pending));
                    out.objects[i].tags = new;
                }
                *h
            }
            None => {
                let h = fresh();
                let mut tags = vec![
                    RawTag { code: 5, value: h.hex() },
                    RawTag { code: 102, value: "{ACAD_REACTORS".into() },
                    RawTag { code: 330, value: dict.hex() },
                    RawTag { code: 102, value: "}".into() },
                    RawTag { code: 330, value: dict.hex() },
                    RawTag { code: 100, value: "AcDbPlotSettings".into() },
                ];
                let page = named_page(s);
                let groups = plot_settings_groups(d, s, &page, Some(&s.name));
                let marker = named_unit_marker(&page, written_units(&groups));
                let pending = pending_fit_scale(&page);
                tags.extend(groups);
                tags.extend(with_named_xdata(&[], marker, pending));
                added.push(ForeignObject { handle: h, kind: "PLOTSETTINGS".into(), tags });
                h
            }
        };
        let code = o.and_then(|h| keys.get(&h)).map_or(350, |(_, code)| *code);
        entries.push(RawTag { code: 3, value: key_of(s, *o) });
        entries.push(RawTag { code, value: handle.hex() });
    }
    // The dictionary: its entries naming its PLOTSETTINGS objects replaced by the setups', where
    // the first of them was (else after its other entries: before the AcDbDictionaryWithDefault
    // groups of a dictionary with a default, or its xdata).
    let after_entries = |t: &RawTag| t.code >= 1000 || (t.code == 100 && t.value.trim() == "AcDbDictionaryWithDefault");
    let at = listed.first().map_or_else(|| dtags.iter().position(after_entries).unwrap_or(dtags.len()), |(i, _, _, _)| *i);
    // The objects of setups no longer in the drawing are left out (what they own goes with them).
    let live: HashSet<Handle> = objects.iter().flatten().copied().collect();
    let gone: HashSet<Handle> = ours.keys().copied().filter(|h| !live.contains(h)).collect();
    // Replaced: the first entry of each kept object, any entry of an object left out, and the
    // entries of objects read but not kept (their setups are written as new objects).
    // The last two are defensive: `dxf_raw::finish` also drops entries naming objects not written.
    let first: HashSet<usize> = listed.iter().map(|(i, ..)| *i).collect();
    let mut skip: HashSet<usize> = HashSet::new();
    for (k, v, _, _, h) in &all {
        if first.contains(k) || h.is_some_and(|h| gone.contains(&h) || (read.contains(&h) && !ours.contains_key(&h))) {
            skip.extend([*k, *v]);
        }
    }
    let mut new: Vec<RawTag> = Vec::with_capacity(dtags.len() + entries.len());
    for (i, t) in dtags.iter().enumerate() {
        if i == at {
            new.append(&mut entries);
        }
        if !skip.contains(&i) {
            new.push(t.clone());
        }
    }
    new.append(&mut entries);
    out.objects[di].tags = new;
    out.objects.retain(|o| !gone.contains(&o.handle));
    out.objects.extend(added);
    Some(out)
}

/// The named page setups: the `ACAD_PLOTSETTINGS` dictionary and a PLOTSETTINGS object for each
/// (Autodesk DXF Reference, PLOTSETTINGS), owned by the dictionary.
fn write_page_setup_objects(w: &mut W, d: &Drawing, root_dict: &str, dict: &str, setups: &[(&NamedPageSetup, String)]) {
    w.s(0, "DICTIONARY");
    w.s(5, dict);
    w.group("ACAD_REACTORS", 330, &[root_dict]);
    w.s(330, root_dict);
    w.s(100, "AcDbDictionary");
    w.i(281, 1);
    for (s, h) in setups {
        w.s(3, &s.name);
        w.s(350, h);
    }
    for (s, h) in setups {
        w.s(0, "PLOTSETTINGS");
        w.s(5, h);
        w.group("ACAD_REACTORS", 330, &[dict]);
        w.s(330, dict);
        w.s(100, "AcDbPlotSettings");
        let page = named_page(s);
        let start = w.t.len();
        write_plot_settings(w, d, &page, s.model, Some(&s.name));
        let units = w.t[start..].iter().find(|t| t.code == 72).map(Tag::i64);
        let unit_marker = named_unit_marker(&page, units);
        let pending_scale = pending_fit_scale(&page);
        if unit_marker.is_some() || pending_scale.is_some() {
            w.s(1001, dxf_ext::APP);
            if let Some(m) = unit_marker {
                w.s(1000, "PSUNITS");
                w.s(1002, "{");
                w.i(1070, m);
                w.s(1002, "}");
            }
            if let Some(scale) = pending_scale {
                w.s(1000, "PSFITSCALE");
                w.s(1002, "{");
                w.f(1040, scale);
                w.s(1002, "}");
            }
        }
    }
}

fn write_associative_objects(w: &mut W, plan: &ObjectWritePlan<'_>) {
    let cx = plan.cx;
    // Dimension associativity: extension dictionary + DIMASSOC per dimension.
    let mut assoc: Vec<(&Handle, &AssocObj)> = cx.assoc.iter().collect();
    assoc.sort_by_key(|(h, _)| **h);
    for (dim, a) in assoc {
        let dh = dim.hex();
        w.s(0, "DICTIONARY");
        w.s(5, a.xdict.clone());
        w.group("ACAD_REACTORS", 330, &[&dh]);
        w.s(330, dh.clone());
        w.s(100, "AcDbDictionary");
        w.i(280, 1);
        w.i(281, 1);
        w.s(3, "ACAD_DIMASSOC");
        w.s(360, a.handle.clone());
        // An annotative dimension's contexts share the dictionary.
        if let Some(o) = cx.anno.objs.get(dim) {
            w.t.extend(crate::dxf_anno::xdict_entry(o));
        }
        w.s(0, "DIMASSOC");
        w.s(5, a.handle.clone());
        w.group("ACAD_REACTORS", 330, &[&a.xdict]);
        w.s(330, a.xdict.clone());
        w.s(100, "AcDbDimAssoc");
        w.s(330, dh);
        w.i(90, a.flags);
        w.i(70, 0);
        w.i(71, 0);
        for r in &a.refs {
            w.s(1, "AcDbOsnapPointRef");
            w.i(72, r.osnap);
            w.s(331, r.main.hex());
            w.i(73, if r.segment > 0 { 2 } else { 0 });
            w.i(91, r.segment);
            w.s(301, "");
            w.f(40, r.param);
            w.p(10, r.point);
            if let Some(o) = r.other {
                w.s(332, o.hex());
                w.i(74, 0);
                w.i(92, 0);
                w.s(302, "");
            }
            w.i(75, 0);
        }
    }
}

/// The annotation scale contexts of annotative text, MText and dimensions.
fn write_annotation_objects(w: &mut W, plan: &ObjectWritePlan<'_>) {
    let mut annos: Vec<(&Handle, &crate::dxf_anno::Obj)> = plan.cx.anno.objs.iter().collect();
    annos.sort_by_key(|(h, _)| **h);
    for (h, o) in annos {
        if let Some(e) = plan.d.entity(*h) {
            w.t.extend(crate::dxf_anno::objects(plan.d, e, o, &|m| plan.cx.mleader_tags(plan.d, m)));
        }
    }
}

fn write_objects(w: &mut W, plan: ObjectWritePlan<'_>) {
    // Groups (members that still exist) and multileader styles.
    let group_owner = plan.group_dict.clone();
    let mut written: std::collections::HashSet<String> = w.t.iter().filter(|t| t.code == 5).map(Tag::str).collect();
    written.extend(crate::dxf_raw::unknown_handles(plan.d));
    let groups: Vec<(&Group, String)> =
        plan.d.groups.iter().filter(|g| !g.name.is_empty()).zip(plan.cx.group_handles.iter()).map(|(g, h)| (g, h.clone())).collect();
    let mleader_dict = w.h();
    let mleader_handles: Vec<String> = plan.cx.mleader_styles.iter().map(|(_, h)| h.clone()).collect();
    let page_setups = page_setup_handles(w, plan.d);
    write_root_group_objects(w, &plan, &groups, &group_owner, &written, &mleader_dict, page_setups.as_ref().map(|(h, _)| h.as_str()));
    write_style_objects(w, &plan, &mleader_dict, &mleader_handles);
    write_named_objects(w, &plan);
    if let Some((dict, setups)) = &page_setups {
        write_page_setup_objects(w, plan.d, plan.root_dict, dict, setups);
    }
    let layer_states = {
        let refs = crate::dxf_layer_states::Refs {
            layers: &w.layers,
            ltypes: &plan.cx.ltypes,
            pstyles: &w.pstyles,
            colour_dependent: plan.d.header.i64("PSTYLEMODE", 1) != 0,
        };
        crate::dxf_layer_states::objects(&plan.cx.layer_states, &plan.d.layer_states, &refs)
    };
    w.t.extend(layer_states);
    write_associative_objects(w, &plan);
    write_annotation_objects(w, &plan);
    write_layout_objects(w, &plan);
    // Raster image definitions.
    w.t.extend(crate::dxf_image::objects(&plan.cx.images, plan.root_dict));
    w.s(0, "ENDSEC");
}

/// The next free `*D` block name at or after `*D{n}`: free of the drawing's
/// blocks and of preserved layout block names (`taken`, upper case) alike.
fn fresh_dim_name(d: &Drawing, n: &mut usize, taken: &HashSet<String>) -> String {
    let mut name = format!("*D{n}");
    while d.block(&name).is_some() || taken.contains(&name.to_ascii_uppercase()) {
        *n += 1;
        name = format!("*D{n}");
    }
    *n += 1;
    name
}

type DimDef = (String, String, Vec<Entity>);

/// Whether `e` lies in a layout's paper space (a negative DIMLFAC applies there only). An object
/// in a block definition is in no space, so it counts as model space: one `*D` block serves every
/// insert of the definition. The renderer goes by the space of the insert instead, so for a
/// dimension in a block inserted on a layout the two can differ.
fn in_paper(d: &Drawing, e: &Entity) -> bool {
    d.space_of(e.handle).is_some_and(|s| s.is_paper())
}

/// An annotative dimension's blocks, one per annotation scale (its default scale's is the
/// dimension's own); `None` when it has no scales.
fn annotative_dimension_blocks(
    d: &Drawing,
    e: &Entity,
    n: &mut usize,
    taken: &HashSet<String>,
    w: &mut W,
    (cx, dim_defs): (&mut Ctx, &mut Vec<DimDef>),
) -> Option<Vec<String>> {
    // Only dimensions have a block per scale (text and multileaders have none).
    if !matches!(e.kind, EntityKind::Dimension(_)) {
        return None;
    }
    let (scales, default) = crate::dxf_anno::scales(d, e);
    let mut names = Vec::new();
    for s in &scales {
        let at = crate::dxf_anno::at_scale(e, s.factor());
        let EntityKind::Dimension(sdm) = &at.kind else { continue };
        let ents = dim_block_entities(d, sdm, &e.common.layer, in_paper(d, e));
        let name = fresh_dim_name(d, n, taken);
        dim_defs.push((name.clone(), w.h(), ents));
        names.push(name);
    }
    cx.dim_blocks.insert(e.handle, names.get(default)?.clone());
    Some(names)
}

/// The dimensions' anonymous blocks, and the blocks of each annotative dimension by scale (from
/// The scales annotative text, MText and dimensions support that the drawing's scale list lacks
/// (each context names its SCALE object, so they are added to the list written).
fn missing_anno_scales(d: &Drawing, all_spaces: &[&EntityStore]) -> Vec<cadcraft_doc::AnnoScale> {
    let mut extra: Vec<cadcraft_doc::AnnoScale> = Vec::new();
    for e in all_spaces.iter().flat_map(|s| s.iter()).filter(|e| crate::dxf_anno::has_contexts(e)) {
        for s in crate::dxf_anno::scales(d, e).0 {
            let known = |x: &cadcraft_doc::AnnoScale| x.is_valid() && x.name.eq_ignore_ascii_case(&s.name);
            if !d.scales.iter().any(known) && !extra.iter().any(known) && extra.len() < cadcraft_doc::MAX_SCALES {
                extra.push(s);
            }
        }
    }
    extra
}

/// Plan the annotation scale contexts of annotative text, MText and dimensions: their objects in
/// `cx.anno`, and the extension dictionaries made for them in `w.xdicts`.
fn plan_anno_contexts(
    d: &Drawing,
    all_spaces: &[&EntityStore],
    scales: &[(&cadcraft_doc::AnnoScale, String)],
    anno_dim_blocks: &HashMap<Handle, Vec<String>>,
    w: &mut W,
    cx: &mut Ctx,
) {
    let scale_handle = |name: &str| scales.iter().find(|(s, _)| s.name.eq_ignore_ascii_case(name)).map(|(_, h)| h.clone());
    for e in all_spaces.iter().flat_map(|s| s.iter()).filter(|e| crate::dxf_anno::has_contexts(e)) {
        let xdict = cx.assoc.get(&e.handle).map(|a| a.xdict.clone());
        let blocks = anno_dim_blocks.get(&e.handle).map(Vec::as_slice);
        if let Some(o) = crate::dxf_anno::plan_one(d, e, scale_handle, xdict, blocks, || w.h()) {
            if o.own_xdict {
                w.xdicts.insert(e.handle, o.xdict.clone());
            }
            cx.anno.objs.insert(e.handle, o);
        }
    }
}

/// AutoCAD 2008, the 2007 format: `contexts`).
fn dimension_block_definitions(
    d: &Drawing,
    all_spaces: &[&EntityStore],
    (dim_plan, contexts): (&super::blocks::DimBlockPlan, bool),
    taken: &HashSet<String>,
    w: &mut W,
    cx: &mut Ctx,
) -> (Vec<DimDef>, HashMap<Handle, Vec<String>>) {
    let mut dim_defs = Vec::new();
    let mut anno_dim_blocks: HashMap<Handle, Vec<String>> = HashMap::new();
    let mut n = 1;
    let mut reused_handles = std::collections::HashSet::new();
    for st in all_spaces {
        for e in st.iter() {
            if contexts
                && crate::dxf_anno::has_contexts(e)
                && let Some(names) = annotative_dimension_blocks(d, e, &mut n, taken, w, (cx, &mut dim_defs))
            {
                anno_dim_blocks.insert(e.handle, names);
                continue;
            }
            if let EntityKind::Dimension(dm) = &e.kind {
                let reused = dim_plan.reuse.get(&e.handle);
                let ents: Vec<Entity>;
                // A dimension still linked to the block it was read with hasn't changed since
                // (edits drop the link, and the screen draws that block): the block is written
                // as read, so other programs show it as they drew it. A linked block whose
                // name a layout holds is not reused under it (two definitions would clash):
                // the dimension takes a fresh generated name instead.
                let name = if let Some(b) = reused.filter(|b| !taken.contains(&b.name.to_ascii_uppercase())) {
                    if b.entities.is_empty() {
                        let mut fresh = dim_block_entities(d, dm, &e.common.layer, in_paper(d, e));
                        reuse_handles(&mut fresh, b, &mut reused_handles);
                        ents = fresh;
                    } else {
                        ents = b.entities.iter().map(|x| x.as_ref().clone()).collect();
                        reused_handles.extend(ents.iter().map(|x| x.handle).filter(|h| h.0 != 0));
                        cx.dim_blocks_as_read.insert(e.handle);
                    }
                    cx.dim_block_props.insert(b.name.clone(), b.clone());
                    b.name.clone()
                } else if let Some(b) = reused {
                    // The linked picture's name is held by a layout: keep its
                    // contents (and as-read handling), only the name changes.
                    if b.entities.is_empty() {
                        let mut fresh = dim_block_entities(d, dm, &e.common.layer, in_paper(d, e));
                        reuse_handles(&mut fresh, b, &mut reused_handles);
                        ents = fresh;
                    } else {
                        ents = b.entities.iter().map(|x| x.as_ref().clone()).collect();
                        reused_handles.extend(ents.iter().map(|x| x.handle).filter(|h| h.0 != 0));
                        cx.dim_blocks_as_read.insert(e.handle);
                    }
                    let new_name = fresh_dim_name(d, &mut n, taken);
                    cx.dim_block_props.insert(new_name.clone(), b.clone());
                    cx.dim_block_renames.insert(b.name.to_ascii_uppercase(), new_name.clone());
                    new_name
                } else {
                    ents = dim_block_entities(d, dm, &e.common.layer, in_paper(d, e));
                    fresh_dim_name(d, &mut n, taken)
                };
                let brh = w.h();
                cx.dim_blocks.insert(e.handle, name.clone());
                dim_defs.push((name, brh, ents));
            }
        }
    }
    (dim_defs, anno_dim_blocks)
}

fn arrow_block_definitions(
    d: &Drawing,
    every: &[&Entity],
    user_blocks: &[(String, String, &Block)],
    taken: &HashSet<String>,
    w: &mut W,
    cx: &mut Ctx,
) -> Vec<(String, String, Vec<Entity>)> {
    let mut arrow_names: Vec<String> = Vec::new();
    for s in &d.dim_styles {
        arrow_names.extend([s.arrow_block.clone(), s.arrow_block1.clone(), s.arrow_block2.clone(), s.leader_arrow_block.clone()]);
    }
    // The arrowheads a dimension's or a leader's own overrides name, and those set for new
    // dimensions beside the current style: a DWG header holds them as handles of their blocks.
    let set = d.dim_overrides();
    let own = every.iter().filter_map(|e| match &e.kind {
        EntityKind::Dimension(dm) => Some(&dm.overrides),
        EntityKind::Leader(l) => Some(&l.overrides),
        _ => None,
    });
    for overrides in std::iter::once(&set).chain(own) {
        for (k, v) in overrides {
            let Some(f) = DimStyle::field_name(k).filter(|f| f.starts_with("arrowBlock") || *f == "leaderArrowBlock") else { continue };
            if let Some(s) = dxf_ext::canonical(f, v).as_ref().and_then(|v| v.as_str()) {
                arrow_names.push(s.to_string());
            }
        }
    }
    let mut arrow_defs: Vec<(String, String, Vec<Entity>)> = Vec::new();
    for name in arrow_names {
        let key = name.trim().to_ascii_uppercase();
        if key.is_empty() || cx.arrows.contains_key(&key) {
            continue;
        }
        // A request naming a block renamed for a layout collision points at the
        // renamed user block under its new name, not at whatever occupies the
        // canonical variant slot.
        if let Some(new_name) = cx.block_renames.get(&key)
            && let Some((_, h, _)) = user_blocks.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(new_name))
        {
            cx.arrows.insert(key, h.clone());
            continue;
        }
        // A user block under a preserved layout name is not reused for the arrow:
        // the layout's record carries that name, so reusing it would write two.
        if !taken.contains(&key)
            && let Some((_, h, _)) = user_blocks.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(name.trim()))
        {
            cx.arrows.insert(key, h.clone());
            continue;
        }
        let Some((bname, kind)) = dxf_ext::arrow_block_name(&name) else { continue };
        // The canonical spelling of a renamed block's name misses the rename map
        // above (keyed by the original): look the canonical name up directly,
        // so `Dot` finds the block `_DOT` was renamed to — and nothing else.
        // No mapping means the canonical block (if any) is used as-is below.
        if let Some(new_name) = cx.block_renames.get(&bname.to_ascii_uppercase())
            && let Some((_, h, _)) = user_blocks.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(new_name))
        {
            cx.arrows.insert(key, h.clone());
            continue;
        }
        // A preserved layout name (_DOT and the like) is taken too: walk the
        // trailing-underscore variants (which arrowhead parsing filters out —
        // _DOT_ still reads back as Dot, where _DOT1 would read as
        // ClosedFilled), reusing a variant an earlier request already defined
        // instead of defining the same arrowhead twice under _DOT_ and _DOT__.
        let h = {
            let mut alloc = bname.clone();
            let mut suffix = 0;
            loop {
                if let Some((_, h, _)) = arrow_defs.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(&alloc)) {
                    break h.clone();
                }
                // A user block is reused only at the canonical name: at a
                // suffixed variant an unrelated user block (its `_DOT_`) must
                // not become the arrow's geometry — the generated standard
                // definition takes the next free variant instead.
                if suffix == 0
                    && !taken.contains(&alloc.to_ascii_uppercase())
                    && let Some((_, h, _)) = user_blocks.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(&alloc))
                {
                    break h.clone();
                }
                if !taken.contains(&alloc.to_ascii_uppercase()) && !user_blocks.iter().any(|(n, _, _)| n.eq_ignore_ascii_case(&alloc)) {
                    let h = w.h();
                    arrow_defs.push((alloc, h.clone(), arrow_block_entities(kind)));
                    break h;
                }
                suffix += 1;
                alloc = format!("{bname}{}", "_".repeat(suffix));
            }
        };
        cx.arrows.insert(key, h);
    }

    arrow_defs
}

fn table_block_definitions(
    d: &Drawing,
    every: &[&Entity],
    ps_brs: &[(String, String, &Layout)],
    w: &mut W,
    cx: &mut Ctx,
) -> Vec<(String, String, Vec<Entity>)> {
    // Preserved layout block names share this namespace: a layout stored as
    // *T1 must not collide with a generated table block of the same name
    // (on reopen the table's geometry would route into the layout). Renamed
    // user-block output names are reserved too, for the same reason.
    let mut layout_names: HashSet<String> = ps_brs.iter().map(|(n, _, _)| n.to_ascii_uppercase()).collect();
    layout_names.extend(cx.block_renames.values().map(|n| n.to_ascii_uppercase()));
    let mut table_defs = Vec::new();
    let mut tn = 1;
    for e in every {
        if let EntityKind::Table(t) = &e.kind {
            if cx.tables.contains_key(&e.handle) {
                continue;
            }
            let mut name = format!("*T{tn}");
            while d.block(&name).is_some() || layout_names.contains(&name.to_ascii_uppercase()) {
                tn += 1;
                name = format!("*T{tn}");
            }
            tn += 1;
            let brh = w.h();
            cx.tables.insert(e.handle, (name.clone(), brh.clone()));
            let block = match cx.kept_table(d, e, t) {
                // Copies of a table share what was kept, so the entities get handles of their own.
                Some(k) => k
                    .block
                    .iter()
                    .cloned()
                    .map(|mut e| {
                        e.handle = Handle(0);
                        e
                    })
                    .collect(),
                None => table_block_entities(d, t, &e.common.layer),
            };
            table_defs.push((name, brh, block));
        }
    }

    table_defs
}

fn plan_dimension_associations(d: &Drawing, all_spaces: &[&EntityStore], w: &mut W, cx: &mut Ctx) {
    for st in all_spaces {
        for e in st.iter() {
            if let EntityKind::Dimension(dm) = &e.kind {
                let (flags, refs) = std_assoc_refs(d, dm);
                if !refs.is_empty() {
                    let assoc = AssocObj { xdict: w.h(), handle: w.h(), flags, refs };
                    // Source geometry must name the DIMASSOC as well, or other readers do not
                    // follow later edits. Both objects of an intersection need the reactor.
                    for source in assoc.refs.iter().flat_map(|r| std::iter::once(r.main).chain(r.other)) {
                        // common_x already gives the dimension its own DIMASSOC reactor.
                        if source == e.handle {
                            continue;
                        }
                        let reactors = w.reactors.entry(source).or_default();
                        if !reactors.contains(&assoc.handle) {
                            reactors.push(assoc.handle.clone());
                        }
                    }
                    cx.assoc.insert(e.handle, assoc);
                }
            }
        }
    }
}

/// Renames for user blocks colliding with preserved layout names (see the
/// call site): upper-case original name -> written name.
fn renamed_user_blocks(d: &Drawing, layout_names: &HashSet<String>, dim_plan: &super::blocks::DimBlockPlan) -> HashMap<String, String> {
    let mut block_renames: HashMap<String, String> = HashMap::new();
    let mut taken_all: HashSet<String> = layout_names.iter().cloned().collect();
    taken_all.extend(d.blocks.keys().map(|k| k.to_ascii_uppercase()));
    for b in d.blocks.values() {
        if b.name.is_empty() || dim_plan.skip.contains(&b.name.to_ascii_uppercase()) || !layout_names.contains(&b.name.to_ascii_uppercase()) {
            continue;
        }
        // The suffix fits within the 255-byte block-name limit: the base is
        // truncated on a char boundary to make room for it.
        let fit = |suffix: &str| {
            let room = 255usize.saturating_sub(suffix.len());
            let mut base = b.name.clone();
            if base.len() > room {
                let mut cut = room;
                while cut > 0 && !base.is_char_boundary(cut) {
                    cut -= 1;
                }
                base.truncate(cut);
            }
            format!("{base}{suffix}")
        };
        let new_name = if crate::dxf_ext::arrow_block_name(&b.name).is_some() {
            // Variants hang off the name's underscore-free core, so fitting
            // one within the length limit can never eat into the arrow
            // identity itself (a 255-byte `_DOT___…` must not become `_DO…`).
            let core = b.name.trim_end_matches('_');
            let mut k = 1usize;
            loop {
                let suffix = "_".repeat(k);
                let room = 255usize.saturating_sub(suffix.len());
                let mut base = core.to_string();
                if base.len() > room {
                    let mut cut = room;
                    while cut > 0 && !base.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    base.truncate(cut);
                }
                let cand = format!("{base}{suffix}");
                if !taken_all.contains(&cand.to_ascii_uppercase()) {
                    break cand;
                }
                k += 1;
            }
        } else {
            let mut i = 1u32;
            while taken_all.contains(&fit(&i.to_string()).to_ascii_uppercase()) {
                i += 1;
            }
            fit(&i.to_string())
        };
        taken_all.insert(new_name.to_ascii_uppercase());
        block_renames.insert(b.name.to_ascii_uppercase(), new_name);
    }
    block_renames
}

/// The drawing's DXF tags, declaring `version` in `$ACADVER`, with what `target` (the version the
/// file ends up in) has, and the foreign objects the file keeps, by their handles in the drawing.
/// `bridge`: the text is for the DWG bridge, not a DXF file. The versions alone can't say so: an
/// R2000 DWG is bridged from R2000 text. The bridge's linetypes keep at most
/// [`super::DWG_MAX_LINETYPE_ELEMENTS`] elements; the last value counts those cut.
/// `old_visual_styles`: whether visual styles in the older layout from files before 2013 are written.
/// `dwg_text` is where the DWG save gets the first text a DWG can't place ([`W::dwg_text`]).
pub(super) fn tags_kept_for(
    d: &Drawing,
    version: Version,
    target: Version,
    frozen_341: bool,
    bridge: bool,
    old_visual_styles: bool,
    dwg_text: Option<&mut crate::Result<()>>,
) -> (Vec<Tag>, std::collections::HashSet<Handle>, usize) {
    // An in-place block edit in progress is not written: the drawing as before it.
    let committed = d.committed();
    let d: &Drawing = &committed;
    // XCLIP boundaries go into the foreign data the raw writer places on the references.
    let clipped = crate::dxf_clip::prepare(d);
    let d: &Drawing = clipped.as_ref().unwrap_or(d);
    // So does what an edited table's content object says.
    let tables = crate::dxf_table_content::prepare(d);
    let d: &Drawing = tables.as_ref().unwrap_or(d);
    // Structural handles start above every entity handle, and skip what the file read has.
    let mut w = W {
        dwg_text,
        t: Vec::new(),
        next: structural_start(d),
        used: entity_handles(d).chain(super::file_handles(d)).collect(),
        pstyles: HashMap::new(),
        layers: HashMap::new(),
        ucss: HashMap::new(),
        vport_ucs: Vec::new(),
        reactors: hatch_reactors(d),
        xdicts: HashMap::new(),
    };
    // Pre-allocate handles for block records.
    let paper_layouts = d.paper_space_layouts();
    let ms_br = w.h();
    // Xrefs are saved as references: without their objects and the symbols that came with them.
    let saved_view = crate::dxf_xref::saved_view(d);
    let d = saved_view.as_ref().unwrap_or(d);
    let ps_brs: Vec<(String, String, &Layout)> =
        Layout::block_record_names(&paper_layouts).into_iter().zip(&paper_layouts).map(|(name, l)| (name, String::new(), *l)).collect();
    let ps_brs: Vec<(String, String, &Layout)> = ps_brs.into_iter().map(|(n, _, l)| (n, w.h(), l)).collect();
    // Preserved layout block names are reserved for every generated-name
    // allocator (dimensions, arrows, tables): emitting a second definition
    // under one of these names would route its geometry into the layout on
    // reopen.
    let layout_names: HashSet<String> = ps_brs.iter().map(|(n, _, _)| n.to_ascii_uppercase()).collect();
    // Layouts the writer emits under a different name than the one they
    // stored (the active layout takes `*Paper_Space`, a collision gets a
    // numbered fallback) map the written name back to their source name for
    // foreign BLOCK/BLOCK_RECORD extras and retained-pointer roles, also when
    // another layout writes under that source name (the layouts that exchange
    // `*Paper_Space` names). The reserved `*Model_Space` is not remapped.
    let layout_sources: HashMap<String, String> = ps_brs
        .iter()
        .filter_map(|(written, _, l)| {
            let source = l.block_name.as_deref().filter(|s| !s.is_empty())?;
            let (written_up, source_up) = (written.to_ascii_uppercase(), source.to_ascii_uppercase());
            (written_up != source_up && source_up != "*MODEL_SPACE").then_some((written_up, source_up))
        })
        .collect();
    let paper_sources: HashMap<String, Option<String>> = ps_brs
        .iter()
        .map(|(written, _, l)| (written.to_ascii_uppercase(), l.block_name.as_deref().filter(|s| !s.is_empty()).map(str::to_ascii_uppercase)))
        .collect();
    let dim_plan = dim_block_plan(d);
    let block_renames = renamed_user_blocks(d, &layout_names, &dim_plan);
    let mut user_blocks: Vec<(String, String, &Block)> = d
        .blocks
        .values()
        .filter(|b| !dim_plan.skip.contains(&b.name.to_ascii_uppercase()))
        .map(|b| {
            let name = block_renames.get(&b.name.to_ascii_uppercase()).cloned().unwrap_or_else(|| b.name.clone());
            (name, String::new(), b.as_ref())
        })
        .collect();
    user_blocks.iter_mut().for_each(|b| b.1 = format!("{:X}", 0));
    let user_blocks: Vec<(String, String, &Block)> = user_blocks.into_iter().map(|(n, _, b)| (n, w.h(), b)).collect();
    let mut cx =
        Ctx { paper_views: paper_views(d), target, frozen_341, modern_table_values: !bridge && version >= Version::R2007, bridge, ..Ctx::default() };
    cx.block_renames = block_renames;
    cx.block_records = user_blocks.iter().map(|(n, h, _)| (n.to_ascii_uppercase(), h.clone())).collect();
    let all_spaces: Vec<&EntityStore> = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).collect();
    // Annotation scale contexts (from AutoCAD 2008, the 2007 format). Not through the DWG bridge
    // yet, which doesn't convert them (storytold/craft-libs#2005): a DWG keeps CADCraft's own
    // record of the scales instead, as an older format does.
    let contexts = target >= Version::R2007 && !bridge;
    // Generated dimension names also stay clear of renamed user-block output
    // names (a renamed `*D11` must not be reallocated to a dimension). The
    // arrow allocator keeps the layout-only set: its variant walk must still
    // find and reuse a renamed user arrow block under its variant name.
    let alloc_taken: HashSet<String> = layout_names.iter().cloned().chain(cx.block_renames.values().map(|n| n.to_ascii_uppercase())).collect();
    let (mut dim_defs, anno_dim_blocks) = dimension_block_definitions(d, &all_spaces, (&dim_plan, contexts), &alloc_taken, &mut w, &mut cx);
    // Every entity, including block contents (for arrows, tables and overrides).
    let every: Vec<&Entity> = all_spaces
        .iter()
        .flat_map(|s| s.iter().map(|e| e.as_ref()))
        .chain(d.blocks.values().flat_map(|b| b.entities.iter().map(|e| e.as_ref())))
        .collect();
    // The dimension pictures just named are taken too: an arrowhead allocated under one of
    // their names would be written twice (no user block can hold such a name, so the
    // arrow walk's reuse of user blocks is unaffected).
    let arrow_taken: HashSet<String> = layout_names.iter().cloned().chain(dim_defs.iter().map(|(n, _, _)| n.to_ascii_uppercase())).collect();
    let mut arrow_defs = arrow_block_definitions(d, &every, &user_blocks, &arrow_taken, &mut w, &mut cx);
    let arrow_blocks: HashMap<&str, &str> =
        user_blocks.iter().map(|(n, h, _)| (h.as_str(), n.as_str())).chain(arrow_defs.iter().map(|(n, h, _)| (h.as_str(), n.as_str()))).collect();
    let mut arrow_names: HashMap<String, String> =
        cx.arrows.iter().filter_map(|(key, h)| Some((key.clone(), (*arrow_blocks.get(h.as_str())?).to_string()))).collect();
    // Blocks can differ only in the case of their names: a block of the exact name comes first.
    let exact = user_blocks.iter().map(|(n, _, _)| n).filter(|n| {
        let key = n.to_ascii_uppercase();
        cx.arrows.contains_key(&key) && !arrow_taken.contains(&key)
    });
    arrow_names.extend(exact.map(|n| (n.clone(), n.clone())));
    let mut table_defs = table_block_definitions(d, &every, &ps_brs, &mut w, &mut cx);
    // Image definitions (IMAGEDEF objects) of raster images anywhere in the drawing, and the
    // drawing's IMAGEFRAME, which the RASTERVARIABLES object holds.
    let image_frame = d.header.get("IMAGEFRAME").map(|value| value.as_i64().unwrap_or(1));
    cx.images = crate::dxf_image::plan(every.iter().copied(), image_frame, || w.h());
    cx.mlines = crate::dxf_mline::plan(d, every.iter().copied(), || w.h());
    cx.edge_fit_counts = bridge || target >= Version::R2010;
    cx.linked_texts = crate::dxf_read::mtext_dxf::linked_texts(every.iter().copied());
    plan_dimension_associations(d, &all_spaces, &mut w, &mut cx);
    // GROUP members name their group as a persistent reactor, as AutoCAD writes it (#4578).
    // The handles are allocated here, before the entities are written, so common_x can give
    // each member its back-pointer; write_objects reuses them. Entities kept as raw records
    // (Unknown) are placed by dxf_raw::finish, which gives them theirs, and takes those it leaves
    // out off the GROUP's 340 list again. Members deduplicate per group, not by scanning the
    // reactors earlier groups added.
    let present: std::collections::HashSet<Handle> = every.iter().map(|e| e.handle).collect();
    cx.group_handles = d
        .groups
        .iter()
        .filter(|g| !g.name.is_empty())
        .map(|g| {
            let gh = w.h();
            let mut seen = std::collections::HashSet::new();
            for m in g.members.iter().filter(|m| present.contains(m)) {
                if seen.insert(*m) {
                    w.reactors.entry(*m).or_default().push(gh.clone());
                }
            }
            gh
        })
        .collect();
    let default_table_style = [TableStyle::default()];
    let table_styles: &[TableStyle] = if d.table_styles.is_empty() { &default_table_style } else { &d.table_styles };
    cx.table_styles = table_styles.iter().map(|s| (s.name.clone(), w.h())).collect();
    cx.table_style_names = crate::dxf_ext::ByName::new(&cx.table_styles, |(n, _)| n);
    let default_mleader_style = [MLeaderStyle::default()];
    let mleader_styles: &[MLeaderStyle] = if d.mleader_styles.is_empty() { &default_mleader_style } else { &d.mleader_styles };
    cx.mleader_styles = mleader_styles.iter().map(|s| (s.name.clone(), w.h())).collect();
    cx.mleader_style_names = crate::dxf_ext::ByName::new(&cx.mleader_styles, |(n, _)| n);
    let root_dict = w.h();
    let group_dict = w.h();
    let layout_dict = w.h();
    let table_style_dict = w.h();
    // CADCraft data in XRECORDs of the named object dictionary: (key, handle, text chunks).
    let mut xrecords: Vec<(String, String, Vec<String>)> = Vec::new();
    // The drawing's own next handle: table records and objects are numbered above it, so
    // reading it back (instead of $HANDSEED) keeps their handles across saves (#495).
    xrecords.push((dxf_ext::HANDSEED_KEY.into(), w.h(), vec![format!("{:X}", d.handseed)]));
    if let Some(name) = d.header.get("CMLEADERSTYLE").and_then(HVal::as_str) {
        xrecords.push((dxf_ext::MLEADER_STYLE_KEY.into(), w.h(), vec![name.to_string()]));
    }
    // Only a file that holds the styles all the same says where they came from (an autosave).
    let older_styles = old_visual_styles && version >= Version::R2013 && d.foreign.older_styles;
    xrecords.extend(older_styles.then(|| (dxf_ext::OLDER_STYLES_KEY.into(), w.h(), vec!["1".into()])));
    let ucs_name = model_ucs(d).name;
    if !ucs_name.is_empty() {
        xrecords.push((dxf_ext::UCS_NAME_KEY.into(), w.h(), vec![ucs_name]));
    }
    if let Some(chunks) = dxf_ext::constraint_chunks(&d.constraints, &d.parametric) {
        xrecords.push((dxf_ext::CONSTRAINTS_KEY.into(), w.h(), chunks));
    }
    // Saved layer states: AutoCAD's dictionary holds those it can, CADCraft's record the others.
    cx.layer_states = crate::dxf_layer_states::Plan::new(&d.layer_states, || w.h());
    if let Some(chunks) = dxf_ext::layer_state_chunks(&crate::dxf_layer_states::own(&d.layer_states)) {
        xrecords.push((dxf_ext::LAYER_STATES_KEY.into(), w.h(), chunks));
    }
    for (n, chunks) in dxf_ext::plot_style_records(&d.plot_style_tables).into_iter().enumerate() {
        xrecords.push((dxf_ext::plot_styles_key(n + 1), w.h(), chunks));
    }
    if let Some(chunks) = dxf_ext::anno_chunks(d, contexts) {
        xrecords.push((dxf_ext::ANNOTATION_KEY.into(), w.h(), chunks));
    }
    // The annotation scale list: the ACAD_SCALELIST dictionary of SCALE objects.
    let scale_dict = w.h();
    // Only a drawing that holds WIPEOUTFRAME (set, or read from a file) gets the object. The DXF
    // Reference gives its flag two values, 0 (no frame) and 1 (display frame). "Shown but not
    // plotted" (2) displays the frames, so it is written as 1: where a file keeps the third state
    // is not documented. A file whose own object already says what the drawing holds, or what
    // would be written for it, keeps that object instead (the kept objects are written back as
    // read, with what other applications hung on them), so opening and saving it changes nothing.
    let file_flag = d
        .foreign
        .objects
        .iter()
        .find(|o| o.kind == "WIPEOUTVARIABLES")
        .and_then(|o| o.tags.iter().find(|t| t.code == 70))
        .and_then(|t| t.value.trim().parse::<i64>().ok());
    let wipeout_frame = d
        .header
        .get("WIPEOUTFRAME")
        .and_then(HVal::as_i64)
        .filter(|v| (0..=2).contains(v))
        .filter(|v| file_flag != Some(*v))
        .map(|v| v.min(1))
        .filter(|flag| file_flag != Some(*flag));
    let wipeout_handle = wipeout_frame.map(|_| w.h());
    // Scales annotative objects support that the list lacks are added to it (each context names
    // its SCALE object).
    let extra_scales = if contexts { missing_anno_scales(d, &all_spaces) } else { Vec::new() };
    let scales: Vec<(&cadcraft_doc::AnnoScale, String)> =
        d.scales.iter().filter(|s| s.is_valid()).chain(extra_scales.iter()).map(|s| (s, w.h())).collect();
    if contexts {
        plan_anno_contexts(d, &all_spaces, &scales, &anno_dim_blocks, &mut w, &mut cx);
    }
    // Plot style names used by layers and objects (Normal always), each a placeholder object; in
    // a drawing of named plot styles also those of the layers of saved layer states, which name
    // theirs by placeholder.
    let pstyle_dict = w.h();
    let mut pstyle_names: Vec<String> = vec![cadcraft_doc::NORMAL_STYLE.to_string()];
    let mut seen: std::collections::HashSet<String> = pstyle_names.iter().map(|n| n.to_ascii_uppercase()).collect();
    let named_styles = d.header.i64("PSTYLEMODE", 1) == 0;
    let in_states = d.layer_states.iter().filter(|_| named_styles).flat_map(|s| s.layers.iter());
    let named = d.layers.iter().chain(in_states).map(|l| l.plot_style.as_str()).chain(every.iter().map(|e| e.common.plot_style.as_str()));
    for n in named {
        let n = n.trim();
        let logical = n.is_empty() || n.eq_ignore_ascii_case("bylayer") || n.eq_ignore_ascii_case("byblock");
        if !logical && pstyle_names.len() < dxf_ext::MAX_PLOT_STYLE_NAMES && seen.insert(n.to_ascii_uppercase()) {
            pstyle_names.push(n.to_string());
        }
    }
    let pstyles: Vec<(String, String)> = pstyle_names.into_iter().map(|n| (n, w.h())).collect();
    w.pstyles = pstyles.iter().map(|(n, h)| (n.to_ascii_uppercase(), h.clone())).collect();
    let model_layout = w.h();
    let layout_handles: Vec<String> = ps_brs.iter().map(|_| w.h()).collect();

    let seed_pos = write_header(&mut w, d, version, bridge, &arrow_names);

    write_classes(&mut w, d, &cx, &every, wipeout_frame.is_some());

    let max_dashes = bridge.then_some(super::DWG_MAX_LINETYPE_ELEMENTS);
    let (ltype_handles, linetypes_cut) = write_tables(&mut w, TableWritePlan { d, version, cx: &mut cx, ext: d.extents(&Space::Model), max_dashes });

    // BLOCK_RECORD
    let th = table_head(&mut w, "BLOCK_RECORD", 1 + ps_brs.len() + user_blocks.len() + dim_defs.len() + arrow_defs.len() + table_defs.len());
    let array_records: HashMap<String, &str> = user_blocks
        .iter()
        .map(|(n, h, _)| (n, h))
        .chain(dim_defs.iter().map(|(n, h, _)| (n, h)))
        .map(|(n, h)| (n.to_ascii_uppercase(), h.as_str()))
        .collect();
    let br_rec = |w: &mut W, h: &str, name: &str, layout: Option<&str>, blk: Option<&Block>| {
        w.s(0, "BLOCK_RECORD");
        w.s(5, h);
        w.s(330, th.clone());
        w.s(100, "AcDbSymbolTableRecord");
        w.s(100, "AcDbBlockTableRecord");
        w.s(2, name);
        w.s(340, layout.unwrap_or("0"));
        // User blocks: insertion units (70), explodability (280), uniform scaling (281) and
        // whether references are annotative (`AcadAnnotative` xdata: without it AutoCAD scales
        // the references by their units instead of the annotation scale). Not in a DWG yet: the
        // bridge drops the references' contexts, and the flag alone would have AutoCAD scale them
        // by the annotation scale once more (storytold/craft-libs#2005).
        if let Some(b) = blk {
            w.i(70, i64::from(b.units));
            w.i(280, i64::from(b.explodable));
            w.i(281, i64::from(b.scale_uniformly));
            // Before R2007 readers take the units from the `ACAD` `DesignCenter Data` list (a
            // version, then the units), not from group 70 (#5533). A DWG bridge to such a version needs
            // it too: beside other `ACAD` data the DWG writer doesn't add its own.
            if b.units != 0 && version < Version::R2007 && target < Version::R2007 {
                w.s(1001, "ACAD");
                w.s(1000, "DesignCenter Data");
                w.s(1002, "{");
                w.i(1070, 1);
                w.i(1070, i64::from(b.units));
                w.s(1002, "}");
            }
            if b.annotative && !bridge {
                annotative_xdata(w);
            }
            if let Some(a) = &b.array {
                w.s(1001, dxf_ext::APP);
                // The stored source/replaced names follow the write-time renames
                // (user blocks and dimension pictures alike), independently of
                // the visible items, so ARRAYEDIT reset finds its source.
                let mut a2 = a.clone();
                let remap = |name: &str| {
                    let up = name.to_ascii_uppercase();
                    cx.block_renames.get(&up).or_else(|| cx.dim_block_renames.get(&up)).cloned().unwrap_or_else(|| name.to_string())
                };
                a2.source = remap(&a.source);
                for item in &mut a2.replaced {
                    item.block = remap(&item.block);
                }
                w.xdata(dxf_ext::array_xdata(&a2, |n| array_records.get(&n.to_ascii_uppercase()).map(|h| h.to_string())));
            }
        }
    };
    br_rec(&mut w, &ms_br, "*Model_Space", Some(&model_layout), None);
    for (i, (n, h, _)) in ps_brs.iter().enumerate() {
        br_rec(&mut w, h, n, layout_handles.get(i).map(String::as_str), None);
    }
    for (n, h, b) in &user_blocks {
        br_rec(&mut w, h, n, None, Some(b));
    }
    // A block with another name that a dimension was read with keeps its record's properties
    // (insertion units, explodability) as read (#3299).
    for (n, h, _) in &dim_defs {
        br_rec(&mut w, h, n, None, cx.dim_block_props.get(n).map(|b| b.as_ref()).or_else(|| super::blocks::kept_named_dim_block(d, n)));
    }
    for (n, h, _) in arrow_defs.iter().chain(table_defs.iter()) {
        br_rec(&mut w, h, n, None, None);
    }
    w.s(0, "ENDTAB");
    w.s(0, "ENDSEC");

    // ---------------- BLOCKS ----------------
    w.s(0, "SECTION");
    w.s(2, "BLOCKS");
    let block = |w: &mut W, (name, desc): (&str, &str), brh: &str, base: Vec3, flags: i64, ents: &mut dyn Iterator<Item = &Entity>, paper: bool| {
        let bh = w.h();
        w.s(0, "BLOCK");
        w.s(5, bh);
        w.s(330, brh);
        w.s(100, "AcDbEntity");
        if paper {
            w.i(67, 1);
        }
        w.s(8, "0");
        w.s(100, "AcDbBlockBegin");
        w.s(2, name);
        w.i(70, flags);
        w.p(10, base);
        w.s(3, name);
        w.s(1, "");
        if !desc.is_empty() {
            w.s(4, desc);
        }
        for e in ents {
            entity(w, d, e, brh, false, &cx);
        }
        let eh = w.h();
        w.s(0, "ENDBLK");
        w.s(5, eh);
        w.s(330, brh);
        w.s(100, "AcDbEntity");
        if paper {
            w.i(67, 1);
        }
        w.s(8, "0");
        w.s(100, "AcDbBlockEnd");
    };
    block(&mut w, ("*Model_Space", ""), &ms_br, Vec3::ZERO, 0, &mut std::iter::empty(), false);
    for (i, (n, h, l)) in ps_brs.iter().enumerate() {
        if i == 0 {
            block(&mut w, (n, ""), h, Vec3::ZERO, 0, &mut std::iter::empty(), true);
        } else {
            block(&mut w, (n, ""), h, Vec3::ZERO, 0, &mut sheet_first(l).into_iter(), true);
        }
    }
    for (n, h, b) in &user_blocks {
        block(&mut w, (n, &b.description), h, b.base, if b.anonymous { 1 } else { 0 }, &mut b.entities.iter().map(|e| e.as_ref()), false);
    }
    // Generated geometry entities (dimension, arrowhead and table blocks) need handles; take
    // them from the writer's allocator, which skips the drawing's own handles.
    for (_, _, ents) in dim_defs.iter_mut().chain(arrow_defs.iter_mut()).chain(table_defs.iter_mut()) {
        for e in ents.iter_mut().filter(|e| e.handle.0 == 0) {
            e.handle = Handle(w.next_handle());
        }
    }
    for (n, h, ents) in &dim_defs {
        // A block with another name that a dimension was read with keeps its description, flags
        // and base point as read (#3299); `*D` blocks are anonymous at the origin. A picture
        // regenerated into an empty read block is drawn in world coordinates, so it is at the
        // origin too.
        let src = cx.dim_block_props.get(n).map(|b| b.as_ref()).or_else(|| super::blocks::kept_named_dim_block(d, n));
        let (desc, base, flags) = match src {
            Some(b) => (b.description.as_str(), if b.entities.is_empty() { Vec3::ZERO } else { b.base }, i64::from(b.anonymous)),
            None => ("", Vec3::ZERO, 1),
        };
        block(&mut w, (n, desc), h, base, flags, &mut ents.iter(), false);
    }
    for (n, h, ents) in &arrow_defs {
        block(&mut w, (n, ""), h, Vec3::ZERO, 0, &mut ents.iter(), false);
    }
    for (n, h, ents) in &table_defs {
        block(&mut w, (n, ""), h, Vec3::ZERO, 1, &mut ents.iter(), false);
    }
    w.s(0, "ENDSEC");

    write_entities(&mut w, d, &ms_br, &ps_brs, &cx);

    write_objects(
        &mut w,
        ObjectWritePlan {
            d,
            cx: &cx,
            root_dict: &root_dict,
            group_dict: &group_dict,
            layout_dict: &layout_dict,
            table_style_dict: &table_style_dict,
            pstyle_dict: &pstyle_dict,
            scale_dict: &scale_dict,
            wipeout_vars: wipeout_handle.as_ref().zip(wipeout_frame),
            model_layout: &model_layout,
            ms_br: &ms_br,
            ps_brs: &ps_brs,
            layout_handles: &layout_handles,
            xrecords: &xrecords,
            scales: &scales,
            pstyles: &pstyles,
            table_styles,
            mleader_styles,
            ltype_handles: &ltype_handles,
        },
    );

    w.s(0, "EOF");
    let seed = format!("{:X}", w.next);
    if let Some(t) = w.t.get_mut(seed_pos + 1) {
        *t = Tag::s(5, seed);
    }
    // Only a DXF declares the version it is written for: the DWG bridge writes R2000 text for the
    // DWG writer, which keeps SAT-text solids (#2334). A file of 2010 or earlier, DXF or DWG, has
    // no data store, so a solid whose geometry is only there is left out of it.
    // The DWG bridge keeps proxies in the DWG's own layout.
    let strings = bridge || version >= Version::R2007;
    let kept = crate::dxf_raw::finish(
        &mut w.t,
        d,
        &w.reactors,
        crate::dxf_raw::FinishOpts {
            modern: version >= Version::R2013,
            target_modern: target >= Version::R2013,
            strings,
            old_visual_styles,
            bridge,
            columns_from_xdata: bridge && target >= Version::R2018,
            renames: crate::dxf_raw::BlockRenames {
                user: &cx.block_renames,
                dim: &cx.dim_block_renames,
                layout: &layout_sources,
                paper: &paper_sources,
            },
        },
    );
    // Kept constraint groups go in the order their reader expects: a DXF's own version. The
    // bridge's R2000 text is read as the version its kept groups came from when that is newer
    // (craft-dwg's `encode_kept_noted` declares it), so there they stay as read.
    let read_as =
        if !bridge { version } else { d.foreign.version.as_deref().and_then(Version::for_acadver).filter(|from| *from > version).unwrap_or(version) };
    crate::dxf_raw::constraint_node_order(&mut w.t, read_as >= Version::R2013);
    // Kept render settings take the class-version form of the version the text is read as (#907).
    crate::dxf_raw::render_settings_versions(&mut w.t, d.foreign.version.as_deref().and_then(Version::for_acadver), read_as);
    crate::dxf_raw::data_store(&mut w.t, d, target >= Version::R2013);
    add_class_instance_counts(&mut w.t, target);
    mark_xrefs(&mut w.t, d, &cx.block_renames);
    plot_settings_compatibility(&mut w.t, target);
    (w.t, kept, linetypes_cut)
}

fn plot_settings_compatibility(tags: &mut Vec<Tag>, target: Version) {
    let mut objects = HashSet::new();
    let mut section = String::new();
    let mut section_start = false;
    for tag in tags.iter() {
        if tag.code == 0 {
            section_start = tag.str() == "SECTION";
            if tag.str() == "ENDSEC" {
                section.clear();
            }
        } else if section_start && tag.code == 2 {
            section = tag.str();
            section_start = false;
        } else if section == "OBJECTS" && tag.code == 5 {
            objects.extend(u64::from_str_radix(tag.str().trim(), 16).ok().filter(|handle| *handle != 0));
        }
    }
    let mut kind = String::new();
    let mut subclass = String::new();
    tags.retain(|tag| {
        if tag.code == 0 {
            kind = tag.str();
            subclass.clear();
        } else if tag.code == 100 {
            subclass = tag.str();
        }
        if !matches!(kind.as_str(), "LAYOUT" | "PLOTSETTINGS") {
            return true;
        }
        if subclass == "AcDbPlotSettings" && matches!(tag.code, 76..=78) {
            return target >= Version::R2004;
        }
        if matches!(subclass.as_str(), "AcDbPlotSettings" | "AcDbLayout") && tag.code == 333 {
            return target >= Version::R2007 && u64::from_str_radix(tag.str().trim(), 16).ok().is_some_and(|handle| objects.contains(&handle));
        }
        true
    });
}

/// Whether a standard scale as a file chose it (`file_standard_scale`: code, scale read with it)
/// still stands for `page`'s scale.
fn file_standard_fits(page: &PageSetup, (_, kept): (i64, f64)) -> bool {
    let scale = if page.scale.is_finite() && page.scale > 0.0 { page.scale } else { 1.0 };
    !page.scale_to_fit && kept == scale
}

/// DXF Reference group 91 of CLASS records, the instance count, which came with the 2004 format.
/// From 2004 every CLASS record gets its actual count, counted after `dxf_raw::finish` restores
/// foreign classes and objects (AutoCAD rejects a 2004+ file without it, #635). An R2000 file has
/// none, not even on a class kept from a newer file: AutoCAD LT 2026 stops responding when an
/// R2000 file's CLASS records carry a 91.
fn add_class_instance_counts(tags: &mut Vec<Tag>, target: Version) {
    if target < Version::R2004 {
        let mut in_class = false;
        tags.retain(|t| {
            if t.code == 0 {
                in_class = t.str() == "CLASS";
            }
            !(in_class && t.code == 91)
        });
        return;
    }
    let mut counts: HashMap<String, i64> = HashMap::new();
    let mut classes = 0;
    for t in tags.iter().filter(|t| t.code == 0) {
        let kind = t.str();
        if kind != "CLASS" {
            *counts.entry(kind.to_ascii_uppercase()).or_default() += 1;
        } else {
            classes += 1;
        }
    }

    // One pass into a new list: inserting each missing count in place shifted every later tag,
    // quadratic in the number of CLASS records.
    // Tags move by value (no clone); the old and new buffers coexist while it runs. At most one
    // group 91 is added per CLASS record, so that is all the room the new list needs beyond the old one.
    let old = std::mem::take(tags);
    tags.reserve(old.len() + classes);
    let mut it = old.into_iter();
    let mut pending = it.next();
    while let Some(t) = pending.take() {
        if t.code != 0 || t.str() != "CLASS" {
            tags.push(t);
            pending = it.next();
            continue;
        }
        let mut record = vec![t];
        for n in it.by_ref() {
            if n.code == 0 {
                pending = Some(n);
                break;
            }
            record.push(n);
        }
        let name = record.iter().skip(1).find(|t| t.code == 1).map(Tag::str).unwrap_or_default().to_ascii_uppercase();
        let count = counts.get(&name).copied().unwrap_or(0);
        // The first 91 gets the count; without one, a 91 goes in after the first 90.
        let mut added = record.iter().skip(1).any(|t| t.code == 91);
        let mut replaced = false;
        for (i, t) in record.into_iter().enumerate() {
            let code = t.code;
            if i > 0 && code == 91 && !replaced {
                tags.push(Tag::i(91, count));
                replaced = true;
                continue;
            }
            tags.push(t);
            if i > 0 && code == 90 && !added {
                tags.push(Tag::i(91, count));
                added = true;
            }
        }
    }
}

/// Xref blocks (DXF Reference, BLOCK): bit 4 of group 70 and the external drawing's path in
/// group 1, set on the written BLOCK records of blocks that have an `xref_path`.
fn mark_xrefs(tags: &mut [Tag], d: &Drawing, block_renames: &HashMap<String, String>) {
    // Overlays add bit 8. Keys are the names blocks are written under (after
    // any layout-collision rename), so the path lands on the renamed record,
    // not on a layout holding the original name, and as spelled there, so it does
    // not land on a block whose name differs only in case (#5134).
    let xrefs: HashMap<String, (&str, i64)> = d
        .blocks
        .values()
        .filter_map(|b| {
            let out = block_renames.get(&b.name.to_ascii_uppercase()).cloned().unwrap_or_else(|| b.name.clone());
            Some((out, (b.xref_path.as_deref()?, if b.xref_overlay { 12 } else { 4 })))
        })
        .collect();
    if xrefs.is_empty() {
        return;
    }
    // Inside a BLOCK record: the path once its name (2) says it is an xref.
    let mut block: Option<Option<(&str, i64)>> = None;
    for t in tags.iter_mut() {
        match (t.code, block) {
            (0, _) => block = (t.str() == "BLOCK").then_some(None),
            (2, Some(None)) => block = Some(xrefs.get(&t.str()).copied()),
            (70, Some(Some((_, flags)))) => *t = Tag::i(70, t.i64() | flags),
            (1, Some(Some((p, _)))) => *t = Tag::s(1, p),
            _ => {}
        }
    }
}

#[cfg(test)]
mod class_count_tests {
    use super::*;

    fn record(kind: &str, name: &str, extra: &[Tag]) -> Vec<Tag> {
        let mut r = vec![Tag::s(0, kind), Tag::s(1, name), Tag::i(90, 0)];
        r.extend_from_slice(extra);
        r
    }

    /// The first 91 gets the count, a CLASS without one gets it after its 90, in one pass over many records.
    #[test]
    fn counts_are_set_and_added_in_one_pass() {
        let mut tags = record("CLASS", "FOO", &[]);
        tags.extend(record("CLASS", "BAR", &[Tag::i(91, 7), Tag::i(91, 8)]));
        for i in 0..50_000 {
            tags.extend(record("CLASS", &format!("X{i}"), &[]));
        }
        tags.push(Tag::s(0, "FOO"));
        let started = std::time::Instant::now();
        add_class_instance_counts(&mut tags, Version::R2018);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(&tags[..4], &[Tag::s(0, "CLASS"), Tag::s(1, "FOO"), Tag::i(90, 0), Tag::i(91, 1)]);
        assert_eq!(&tags[4..9], &[Tag::s(0, "CLASS"), Tag::s(1, "BAR"), Tag::i(90, 0), Tag::i(91, 0), Tag::i(91, 8)]);
        assert_eq!(tags.iter().filter(|t| t.code == 91).count(), 50_003);
    }
}
