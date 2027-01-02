//! Properties: per-object property edits, current properties, CHPROP, MATCHPROP, linetypes, units,
//! RENAME.

mod change;
pub(crate) use change::common_elevation;
mod chprop;
mod dash_units;
mod matchprop;
mod rename;
mod set;
pub(crate) mod xdata;

pub use matchprop::MatchProps;
use set::run_set;
pub(in crate::cmd) use set::{LeftOut, set_arc_text};

use cadcraft_color::Color;
use cadcraft_doc::{EntityKind, Lineweight, TableStyle, Transparency};
use serde_json::{Value, json};

use super::{CommandSpec, always, bad, bool_or, f64_req, find_command, ok, point_req, str_param, targets};

use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("properties", "Properties", run_get).menu(&["Modify", "Properties"]).alias(&["pr", "props", "ch"]).params("{handles?} → properties of the selection").noundo().report_only(),
        CommandSpec::new("properties.set", "Set Properties", run_set).params(
            "{handles?, layer?, color?, linetype?, lineweight?, ltscale?, thickness?, transparency?: \"ByLayer\" | \"ByBlock\" | 0..90, visible?, annotative?, \
             <geometry fields: radius, center, start, end, text, height, rotation…>, text: style?, justify?, oblique?, backwards?, upsideDown?, positionX/Y/Z?, alignmentX/Y?, \
             text along an arc: text?, style?, font?, bigFont? (with a font of its own), height?, widthFactor?, letterSpacing?, justify?: fit | left | right | center, side?: convex | concave, \
             direction?: outward | inward, reversed?, bold?, italic?, underline?, arcOffset?, leftOffset?, rightOffset?, centerX/Y/Z?, radius?, startAngle?, endAngle?, \
             mtext: style?, justify?, lineSpacing?, lineSpacingDistance?, lineSpacingStyle?: atLeast | exactly, positionX/Y/Z?, \
             dimension: dimStyle?, textOverride?, textRotation?, textPositionX/Y?, prefix?, suffix?, altPrefix?, altSuffix?, dimScale?, precision?, \
             layout viewport: locked?, scale?: paper units per model unit | \"1:50\" (a viewport's only when every object of the call is a viewport, \
             refused while one of them is locked, unless `locked` is false), \
             <dimension style variables (field or DIM* name, e.g. textHeight / DIMTXT) set as overrides of each dimension>, clearOverrides?, clear?: [variable], \
             multileaders: text?, style?, height?, dogleg? (attached text and block move with the landing's end), arrowSize?, \
             leaders: arrow?: bool, arrowSize? (an override of the leader's dimension style), clearOverrides?, clear?: [variable], \
             polylines: closed?, width? (not on 3D ones), 3D polylines: vertex?: index from 0, with vertexX/Y/Z?, \
             xdata?: {\"APP\": [[code, value], …] | null} (replaces or removes that application's extended data; codes 1000–1071, points as [1010, [x, y, z]]), \
             hyperlink?: an address (or \"#\" and a layout or view of this drawing; \"\" takes the link away) | {url?, location?, description?} (as HYPERLINK)} \
             → {changed: objects that took at least one key, locked, message?, ignored: keys no selected object took} (the keys are those of `properties.describe` rows): objects on locked layers \
             (and, during REFEDIT, outside the working set) are left out, and `message` says how many",
        ),
        CommandSpec::new("chprop", "Change Properties", run_set)
            .params("as properties.set, leaving out objects on locked layers (and, during REFEDIT, outside the working set) → {changed, locked, message?} (the command line asks Color, LAyer, LType, ltScale, LWeight, Thickness and TRansparency in turn)")
            .interactive(|_| Ok(Box::new(chprop::ChpropM::new()))),
        CommandSpec::new("change", "Change", change::run_change)
            .alias(&["-ch"])
            .params("{handles?, point?: [x, y], elevation?} → {changed, ignored, differingZ, detachedHatches, locked}: the point moves the nearer end of each line to it (level or plumb with the other end under ORTHOMODE) and, when it is the one object, passes a circle through it or places a text, attribute definition or block reference at it (`ignored` otherwise); `elevation` sets the z of objects whose points share one (`differingZ` otherwise); objects on locked layers are left out (the command line asks Specify change point or [Properties], then about each circle, text, attribute definition and block reference in turn)")
            .interactive(|_| Ok(Box::new(change::ChangeM::new()))),
        CommandSpec::new("properties.describe", "Describe Properties", run_describe)
            .params(
                "{handles?, type?: one of the `types` names, to describe only those objects} → {types: [{type, count}], filter?, count, \
                 groups: [{name, rows: [{key, label, kind, value, varies, display, editable, note?, overridden?, options?: [{value, label}], quick?}]}]} \
                 (each row's `key` is the `properties.set` key that changes it; text, text along an arc, mtext, dimensions, leaders and layout viewports have their own groups)",
            )
            .noundo(),
        CommandSpec::new("matchprop", "Match Properties", matchprop::run_matchprop)
            .menu(&["Modify", "Match Properties"])
            .alias(&["ma", "painter"])
            .params("{source, targets?: [hex] (default: selection), properties?: [name] | {name: bool} (default: all; names: color, layer, linetype, ltscale, lineweight, transparency, thickness, plotStyle, dimension, text, hatch, polyline, viewport, table, multileader)} → {changed}")
            .interactive(|_| Ok(Box::new(matchprop::MatchPropM::new()))),
        CommandSpec::new("color", "Color...", run_color).menu(&["Format", "Color..."]).alias(&["col", "colour"]).params("{color: \"ByLayer\" | \"red\" | 1..255 | \"r,g,b\"}"),
        CommandSpec::new("linetype", "Linetype...", run_linetype).menu(&["Format", "Linetype..."]).alias(&["lt", "ltype"]).params("{current?: name, load?: name | \"*\" (with a file: comma-separated names, wildcards), file?: path to a .lin file | text?: its contents, reload?: bool} or {define: {name, description?, pattern?: [number], replace?: bool}} or {rename: {from: unused name, to: name}} or {delete: exact unused name}"),
        CommandSpec::new("hatch.patterns", "Hatch Patterns", super::hatch::run_patterns)
            .params("{file?: path to a .pat file | text?: its contents, clear?: bool} → {standard, user, added, warnings} (HATCH also takes patternFile | patternText)")
            .enabled(always)
            .noundo(),
        CommandSpec::new("-linetype", "Linetype", run_linetype).params("{current?, load?, file? | text?, reload?} (as LINETYPE)").interactive(|_| Ok(Box::new(linfile::DashLinetype::new()))),
        CommandSpec::new("lweight", "Lineweight...", run_lweight).menu(&["Format", "Lineweight..."]).alias(&["lw", "lineweight"]).params("{lineweight: mm | ByLayer}"),
        CommandSpec::new("ltscale", "Linetype Scale", run_ltscale).alias(&["lts"]).params("{scale}").interactive(|_| Ok(Box::new(LtscaleM))),
        CommandSpec::new("units", "Units...", run_units).menu(&["Format", "Units..."]).alias(&["un"]).params("{lunits?: 1..5, luprec?: 0..8, aunits?: 0..4, auprec?: 0..8, insunits?}"),
        CommandSpec::new("-units", "Units", run_units).alias(&["-un"]).params("(as UNITS)").interactive(|_| Ok(Box::new(dash_units::DashUnits::default()))),
        CommandSpec::new("thickness", "Thickness", run_thickness)
            .menu(&["Format", "Thickness"])
            .params("{thickness} (THICKNESS: the 3D thickness given to new lines, arcs, circles, points and polylines; may be negative) → {thickness}")
            .transparent()
            .interactive(|_| Ok(Box::new(ThicknessM))),
        CommandSpec::new("limits", "Drawing Limits", run_limits)
            .menu(&["Format", "Drawing Limits"])
            .params("{min: [x,y], max: [x,y]} (the command line asks for the lower left, then the upper right corner; Enter keeps each)")
            .interactive(|s| {
                if s.space().is_paper() {
                    return Err(EngineError::Other(LIMITS_PAPER_SPACE.into()));
                }
                Ok(Box::new(LimitsM::default()))
            }),
        CommandSpec::new("style", "Text Style...", run_style)
            .menu(&["Format", "Text Style..."])
            .alias(&["st"])
            .params("{name, font?, bigFont?, height?, widthFactor?, oblique? (degrees), backwards?, upsideDown?, vertical?, annotative?, current?} → styles"),
        CommandSpec::new("style.list", "List Text Styles", run_style_list).params("{} → text styles").noundo(),
        CommandSpec::new("style.rename", "Rename Text Style", run_style_rename).params("{from, to}"),
        CommandSpec::new("style.delete", "Delete Text Style", run_style_delete).params("{name} (not Standard, the current style or one in use)"),
        CommandSpec::new("style.current", "Set Current Text Style", run_style_current).params("{name}"),
        CommandSpec::new("dimstyle", "Dimension Style...", run_dimstyle)
            .menu(&["Format", "Dimension Style..."])
            .alias(&["d", "dst", "ddim"])
            .params("{name, current?, <style fields or DIM* variables, e.g. arrowSize / DIMASZ, DIMTSZ, DIMBLK, DIMTAD, DIMLUNIT…>} → styles"),
        CommandSpec::new("dimstyle.dimension", "Dimension Style...", run_dimstyle).menu(&["Dimension", "Dimension Style..."]).params("same as `dimstyle`"),
        CommandSpec::new("dimstyle.list", "List Dimension Styles", run_dimstyle_list).params("{name?} → styles (with all variables for `name`)").noundo(),
        CommandSpec::new("dimstyle.rename", "Rename Dimension Style", run_dimstyle_rename).params("{from, to}"),
        CommandSpec::new("dimstyle.delete", "Delete Dimension Style", run_dimstyle_delete).params("{name} (not Standard, the current style or one in use)"),
        CommandSpec::new("dimstyle.current", "Set Current Dimension Style", run_dimstyle_current).params("{name}"),
        CommandSpec::new("dimstyle.override", "Dimension Style Override", dim_override)
            .params("{handles?, <style fields or DIM* variables: values>, clear?: bool} (per-dimension overrides; `dimoverride` also takes leaders)"),
        CommandSpec::new("tablestyle", "Table Style...", run_tablestyle)
            .menu(&["Format", "Table Style..."])
            .alias(&["ts"])
            .params("{name, textHeight?, margin?, title?, header?, current?, cellStyle?: {name, …} (see tablestyle.cellstyle)} → styles"),
        CommandSpec::new("mleaderstyle", "Multileader Style...", run_mleaderstyle)
            .menu(&["Format", "Multileader Style..."])
            .alias(&["mls"])
            .params("{name, arrowSize?, textHeight?, landingGap?, dogleg?, textStyle?, annotative?, current?} → styles"),
        CommandSpec::new("ddptype", "Point Style...", run_ptype)
            .menu(&["Format", "Point Style..."])
            .alias(&["ptype"])
            .params("{pdmode, pdsize}"),
        CommandSpec::new("rename", "Rename...", run_rename)
            .menu(&["Format", "Rename..."])
            .alias(&["ren", "-rename"])
            .params("{table: layer|linetype|style|dimstyle|block|mleaderstyle|tablestyle|view|ucs|vport|material|plotstyle, from, to} (not renamed: materials Global, ByLayer and ByBlock, plot style Normal, and plot styles of a drawing of colour-dependent ones, PSTYLEMODE 1)")
            .interactive(|_| Ok(Box::new(rename::RenameM::default()))),
    ]
}

pub(super) fn entity_props(d: &cadcraft_doc::Drawing, e: &cadcraft_doc::Entity) -> Value {
    let mut v = json!({
        "handle": e.handle.hex(),
        "type": e.kind.type_name(),
        "layer": e.common.layer,
        "color": e.common.color.name(),
        "linetype": e.common.linetype,
        "lineweight": e.common.lineweight.name(),
        "ltscale": e.common.ltscale,
        "transparency": transparency_value(e.common.transparency),
        "thickness": e.common.thickness,
        "visible": e.common.visible,
    });
    if cadcraft_doc::can_be_annotative(&e.kind)
        && let Some(o) = v.as_object_mut()
    {
        o.insert("annotative".into(), json!(cadcraft_doc::is_annotative(e)));
        o.insert("annotativeScales".into(), json!(e.common.anno_scales.iter().map(|s| s.name.clone()).collect::<Vec<_>>()));
    }
    if let (Some(link), Some(o)) = (e.common.hyperlink(), v.as_object_mut()) {
        o.insert("hyperlink".into(), super::hyperlink::link_json(&link));
    }
    if let (Some(x), Some(o)) = (xdata::xdata_json(&e.common.xdata), v.as_object_mut()) {
        o.insert("xdata".into(), x);
    }
    let geo = serde_json::to_value(&e.kind).unwrap_or(Value::Null);
    if let (Some(o), Some(g)) = (v.as_object_mut(), geo.as_object()) {
        o.insert("geometry".into(), Value::Object(g.clone()));
        let b = cadcraft_doc::entity_bounds(d, e, 0);
        if !b.is_empty() {
            o.insert("bounds".into(), json!([[b.min.x, b.min.y], [b.max.x, b.max.y]]));
        }
        match &e.kind {
            EntityKind::Line(l) => {
                o.insert("length".into(), json!((l.b - l.a).len()));
                o.insert("angle".into(), json!(l.a.xy().angle_to(l.b.xy()).to_degrees()));
            }
            EntityKind::Circle(c) => {
                o.insert("diameter".into(), json!(c.radius * 2.0));
                o.insert("circumference".into(), json!(c.radius * cadcraft_geom::TAU));
                o.insert("area".into(), json!(c.radius * c.radius * cadcraft_geom::PI));
            }
            EntityKind::Arc(a) => {
                o.insert("arcLength".into(), json!(a.radius * cadcraft_geom::ccw_sweep(a.start, a.end)));
                o.insert("totalAngle".into(), json!(cadcraft_geom::ccw_sweep(a.start, a.end).to_degrees()));
            }
            EntityKind::LwPolyline(p) => {
                let pl = cadcraft_geom::Polyline { vertices: p.vertices.clone(), closed: p.closed };
                o.insert("length".into(), json!(pl.len()));
                if p.closed {
                    o.insert("area".into(), json!(pl.area().abs()));
                }
            }
            _ => {}
        }
    }
    v
}

fn run_get(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let d = s.doc()?;
    if hs.is_empty() {
        let h = &d.header;
        return Ok(json!({
            "selection": "No selection",
            "color": Color::from_aci(h.i64("CECOLOR", 256) as i16).name(),
            "layer": h.str("CLAYER", "0"),
            "linetype": h.str("CELTYPE", "ByLayer"),
            "linetypeScale": h.f64("CELTSCALE", 1.0),
            "lineweight": Lineweight::from_dxf(h.i64("CELWEIGHT", -1) as i16).name(),
            "textStyle": h.str("TEXTSTYLE", "Standard"),
            "dimStyle": h.str("DIMSTYLE", "Standard"),
            "textHeight": h.f64("TEXTSIZE", 0.2),
        }));
    }
    let ents: Vec<Value> = hs.iter().filter_map(|h| d.entity(*h).map(|e| entity_props(d, e))).collect();
    Ok(json!({ "count": ents.len(), "objects": ents }))
}

pub(in crate::cmd) fn parse_color(v: &Value) -> Option<Color> {
    v.as_str()
        .and_then(Color::parse)
        .or_else(|| v.as_i64().filter(|i| (0..=256).contains(i)).and_then(|i| i16::try_from(i).ok()).map(Color::from_aci))
}

/// A transparency as JSON, in the form `properties.set` takes: "ByLayer", "ByBlock" or a percentage.
pub(super) fn transparency_value(t: Transparency) -> Value {
    crate::properties::transparency_value(t)
}

fn run_describe(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let d = s.doc()?;
    Ok(serde_json::to_value(crate::properties::describe(d, &hs, str_param(p, "type"))).unwrap_or(Value::Null))
}

/// "ByLayer", "ByBlock" or a percentage 0..=90 (a number, or a string such as "50" or "50%").
fn parse_transparency(v: &Value) -> Option<Transparency> {
    let pct = match v.as_str() {
        Some(s) if s.trim().eq_ignore_ascii_case("bylayer") => return Some(Transparency::ByLayer),
        Some(s) if s.trim().eq_ignore_ascii_case("byblock") => return Some(Transparency::ByBlock),
        Some(s) => s.trim().trim_end_matches('%').trim_end().parse::<f64>().ok()?,
        None => v.as_f64()?,
    };
    (pct.is_finite() && (0.0..=90.0).contains(&pct)).then(|| Transparency::Percent(pct.round() as u8))
}

fn run_color(s: &mut Session, p: &Value) -> Result<Value> {
    let c = p.get("color").and_then(parse_color).ok_or_else(|| bad("color", "`color` is required"))?;
    set_current_color(s.doc_mut()?, c);
    ok()
}

/// `setvar CECOLOR`: the same input as the `color` command, stored the same way.
pub(crate) fn set_current_color_value(s: &mut Session, v: &Value) -> Option<()> {
    // An out-of-range index is refused here, where `color` folds it to ByLayer.
    let c = match v {
        // "RGB:r,g,b" is how `getvar` reads a true colour back, so a saved value can be restored.
        Value::String(t) => match t.trim().get(..4).filter(|p| p.eq_ignore_ascii_case("rgb:")).and_then(|_| t.trim().get(4..)) {
            Some(triple) => Color::parse(triple).filter(|c| matches!(c, Color::True(_))),
            None => Color::parse(t),
        },
        Value::Number(n) => n.as_i64().and_then(|i| Color::parse(&i.to_string())),
        _ => None,
    }?;
    let d = match s.doc_mut() {
        Ok(d) => d,
        Err(e) => {
            log::debug!("CECOLOR: {e}");
            return None;
        }
    };
    set_current_color(d, c);
    Some(())
}

/// `getvar CECOLOR` as AutoCAD gives it, always text: "BYLAYER", "BYBLOCK", the index ("1" for
/// red) or "RGB:r,g,b".
pub(crate) fn current_color_value(d: &cadcraft_doc::Drawing) -> String {
    if let Some(rgb) = d.header.get("CECOLOR_RGB").and_then(|v| v.as_i64()).and_then(|v| u32::try_from(v).ok()) {
        let cadcraft_color::Rgb(r, g, b) = cadcraft_color::Rgb::from_u32(rgb);
        return format!("RGB:{r},{g},{b}");
    }
    match Color::from_aci(d.header.i64("CECOLOR", 256) as i16) {
        Color::ByLayer => "BYLAYER".into(),
        Color::ByBlock => "BYBLOCK".into(),
        other => other.to_aci().to_string(),
    }
}

/// A true colour keeps its RGB in CECOLOR_RGB (which wins for new objects); any other colour must
/// clear a stale one.
fn set_current_color(d: &mut cadcraft_doc::Drawing, c: Color) {
    match c {
        Color::True(rgb) => {
            d.header.set_i64("CECOLOR", i64::from(cadcraft_color::nearest_aci(rgb)));
            d.header.set_i64("CECOLOR_RGB", i64::from(rgb.to_u32()));
        }
        other => {
            d.header.set_i64("CECOLOR", i64::from(other.to_aci()));
            d.header.vars.remove("CECOLOR_RGB");
        }
    }
}

mod linfile;

fn run_linetype(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(delete) = p.get("delete") {
        let name = delete.as_str().ok_or_else(|| bad("linetype", "delete requires an exact linetype name"))?;
        return super::blocks::purge::delete_linetype(s, name);
    }
    if let Some(rename) = p.get("rename") {
        use super::blocks::purge::{Kind, candidates};
        let from = str_param(rename, "from").ok_or_else(|| bad("linetype", "rename requires the existing name"))?;
        let to = str_param(rename, "to").ok_or_else(|| bad("linetype", "rename requires a new name"))?;
        if !candidates(s.doc()?, Kind::Linetypes).iter().any(|n| n.eq_ignore_ascii_case(from)) {
            return Err(bad("linetype", "the linetype is current, reserved, in use or does not exist"));
        }
        return run_rename(s, &json!({"table":"linetype","from":from,"to":to}));
    }
    if let Some(define) = p.get("define") {
        return define_linetype(s, define);
    }
    if linfile::has_file(p) {
        return linfile::run(s, p);
    }
    let d = s.doc()?;
    let mut additions = Vec::new();
    if let Some(load) = str_param(p, "load") {
        additions = cadcraft_doc::library::standard_linetypes_for(d)
            .into_iter()
            .filter(|lt| (load == "*" || lt.name.eq_ignore_ascii_case(load)) && d.linetype(&lt.name).is_none())
            .collect();
        if additions.is_empty() && load != "*" && d.linetype(load).is_none() {
            return Err(bad("linetype", format!("linetype `{load}` not found in the library")));
        }
    }
    let current = str_param(p, "current");
    if let Some(cur) = current
        && !["bylayer", "byblock"].contains(&cur.to_ascii_lowercase().as_str())
        && d.linetype(cur).is_none()
        && !additions.iter().any(|lt| lt.name.eq_ignore_ascii_case(cur))
    {
        return Err(bad("linetype", format!("linetype `{cur}` is not loaded")));
    }
    let change_current = current.filter(|cur| !d.header.str("CELTYPE", "ByLayer").eq_ignore_ascii_case(cur));
    if !additions.is_empty() || change_current.is_some() {
        let d = s.doc_mut()?;
        d.linetypes.extend(additions);
        if let Some(cur) = change_current {
            d.header.set_str("CELTYPE", cur);
        }
    }
    let d = s.doc()?;
    Ok(
        json!({ "loaded": d.linetypes.iter().map(|l| json!({"name": l.name, "description": l.description})).collect::<Vec<_>>(), "library": cadcraft_doc::library::standard_linetypes().iter().map(|l| l.name.clone()).collect::<Vec<_>>() }),
    )
}

fn define_linetype(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name")
        .map(str::trim)
        .filter(|n| rename::valid_name(n) && !n.chars().any(char::is_control))
        .ok_or_else(|| bad("linetype", "invalid linetype name"))?;
    if ["ByLayer", "ByBlock", "Continuous"].iter().any(|n| name.eq_ignore_ascii_case(n)) {
        return Err(bad("linetype", "reserved linetype name"));
    }
    let description = p
        .get("description")
        .map(|v| v.as_str().filter(|t| t.len() <= 255 && !t.chars().any(char::is_control)).ok_or_else(|| bad("linetype", "invalid description")))
        .transpose()?;
    let pattern = p
        .get("pattern")
        .map(|v| {
            let a = v.as_array().filter(|a| !a.is_empty() && a.len() <= 128).ok_or_else(|| bad("linetype", "a pattern needs 1 to 128 elements"))?;
            let values = a
                .iter()
                .map(|n| n.as_f64().filter(|x| x.is_finite() && x.abs() <= 1e12).ok_or_else(|| bad("linetype", "invalid pattern element")))
                .collect::<Result<Vec<_>>>()?;
            let total: f64 = values.iter().map(|x| x.abs()).sum();
            if total <= 1e-12 || values.iter().all(|x| *x < 0.0) {
                return Err(bad("linetype", "pattern needs a visible dash or dot and a nonzero period"));
            }
            Ok(values)
        })
        .transpose()?;
    let replace = bool_or(p, "replace", false);
    // A replacement names an existing record, so its stored name wins over the trimmed one: a file can
    // define both `Gap` and ` Gap `, and the one asked for is the one to change.
    let name = str_param(p, "name").filter(|raw| replace && *raw != name && s.doc().is_ok_and(|d| d.linetype(raw).is_some())).unwrap_or(name);
    // Validate and construct the entire replacement before taking a mutable drawing.
    // Even an unsuccessful doc_mut() would make a new undo snapshot and discard redo.
    let previous = s.doc()?.linetype(name);
    let updated = if let Some(old) = previous {
        if !replace {
            return Err(bad("linetype", "linetype already exists"));
        }
        let mut updated = old.clone();
        if let Some(pattern) = pattern {
            if old.pattern.iter().any(|e| e.shape.is_some() || e.text.is_some() || e.style.is_some()) {
                return Err(bad("linetype", "cannot replace a complex pattern with a simple one"));
            }
            updated.pattern = pattern.into_iter().map(cadcraft_doc::DashElement::dash).collect();
        }
        if let Some(description) = description {
            updated.description = description.into();
        }
        updated
    } else {
        if replace {
            return Err(bad("linetype", "linetype no longer exists"));
        }
        if let Some(existing) = s.doc()?.linetypes.colliding(name) {
            return Err(bad("linetype", format!("linetype `{}` already exists", existing.name)));
        }
        let pattern = pattern.ok_or_else(|| bad("linetype", "pattern is required"))?;
        cadcraft_doc::Linetype::simple(name, description.unwrap_or_default(), &pattern)
    };
    if previous != Some(&updated) {
        let d = s.doc_mut()?;
        if let Some(slot) = d.linetypes.by_name_mut(name) {
            *slot = updated;
        } else {
            d.linetypes.push(updated);
        }
    }
    Ok(json!({"name":name}))
}

fn run_lweight(s: &mut Session, p: &Value) -> Result<Value> {
    let v = p.get("lineweight").ok_or_else(|| bad("lweight", "`lineweight` is required"))?;
    let code = match v.as_str().map(str::to_ascii_lowercase).as_deref() {
        Some("bylayer") => -1,
        Some("byblock") => -2,
        Some("default") => -3,
        _ => (v.as_f64().ok_or_else(|| bad("lweight", "bad lineweight"))? * 100.0).round().clamp(0.0, 211.0) as i64,
    };
    s.doc_mut()?.header.set_i64("CELWEIGHT", code);
    ok()
}

fn run_ltscale(s: &mut Session, p: &Value) -> Result<Value> {
    let v = f64_req("ltscale", p, "scale")?;
    if v <= 0.0 {
        return Err(bad("ltscale", "scale must be positive"));
    }
    s.doc_mut()?.header.set_f64("LTSCALE", v);
    Ok(json!({ "message": "Regenerating model." }))
}

/// Typed LTSCALE: "Enter new linetype scale factor <1.0000>:".
struct LtscaleM;

impl Interactive for LtscaleM {
    fn name(&self) -> &'static str {
        "LTSCALE"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let cur = s.try_doc().map(|d| d.header.f64("LTSCALE", 1.0)).unwrap_or(1.0);
        Prompt::new("Enter new linetype scale factor", Accept::NUMBER).default(format!("{cur:.4}"))
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let text = match i {
            Input::Enter | Input::Cancel => return Ok(Step::Done),
            Input::Text(t) => t,
            _ => return Ok(Step::Continue),
        };
        let scale = text.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0);
        match scale.map(|v| run_ltscale(s, &json!({ "scale": v }))) {
            Some(Ok(r)) => {
                if let Some(m) = r.get("message").and_then(Value::as_str) {
                    s.echo(m.to_string());
                }
                Ok(Step::Done)
            }
            _ => {
                s.echo("Requires a positive number.");
                Ok(Step::Continue)
            }
        }
    }
}

/// The largest THICKNESS, either way.
const MAX_THICKNESS: f64 = 1e12;

fn thickness_in_range(t: f64) -> bool {
    t.is_finite() && t.abs() <= MAX_THICKNESS
}

fn run_thickness(s: &mut Session, p: &Value) -> Result<Value> {
    let t = f64_req("thickness", p, "thickness")?;
    if !thickness_in_range(t) {
        return Err(bad("thickness", "thickness is out of range (-1e12 to 1e12)"));
    }
    s.doc_mut()?.header.set_f64("THICKNESS", t);
    Ok(json!({ "thickness": t }))
}

/// Format > Thickness and typed THICKNESS: "Enter new value for THICKNESS <0.0000>:".
struct ThicknessM;

impl Interactive for ThicknessM {
    fn name(&self) -> &'static str {
        "THICKNESS"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let cur = s.try_doc().map(|d| d.header.f64("THICKNESS", 0.0)).unwrap_or(0.0);
        Prompt::new("Enter new value for THICKNESS", Accept::NUMBER).default(format!("{cur:.4}"))
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let text = match i {
            Input::Enter | Input::Cancel => return Ok(Step::Done),
            Input::Text(t) => t,
            _ => return Ok(Step::Continue),
        };
        match super::machines::number(&text) {
            Some(t) if thickness_in_range(t) => {
                run_thickness(s, &json!({ "thickness": t }))?;
                Ok(Step::Done)
            }
            Some(_) => {
                s.echo("Requires a value between -1e12 and 1e12.");
                Ok(Step::Continue)
            }
            None => {
                s.echo("Requires a number.");
                Ok(Step::Continue)
            }
        }
    }
}

/// The unit variables (lower-case name, lowest, highest value) shared by UNITS and SETVAR.
pub(crate) const UNIT_RANGES: [(&str, i64, i64); 5] = [("lunits", 1, 5), ("luprec", 0, 8), ("aunits", 0, 4), ("auprec", 0, 8), ("insunits", 0, 24)];

fn run_units(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc_mut()?;
    for (k, lo, hi) in UNIT_RANGES {
        if let Some(v) = p.get(k).and_then(Value::as_i64) {
            d.header.set_i64(&k.to_ascii_uppercase(), v.clamp(lo, hi));
        }
    }
    let h = &d.header;
    Ok(
        json!({ "lunits": h.i64("LUNITS", 2), "luprec": h.i64("LUPREC", 4), "aunits": h.i64("AUNITS", 0), "auprec": h.i64("AUPREC", 0), "insunits": h.i64("INSUNITS", 1) }),
    )
}

const LIMITS_PAPER_SPACE: &str = "A layout's limits are its sheet; switch to Model space to set drawing limits.";

fn run_limits(s: &mut Session, p: &Value) -> Result<Value> {
    let a = point_req("limits", p, "min")?;
    let b = point_req("limits", p, "max")?;
    // Keeping both corners (Enter twice) changes nothing, so it records no undo step and keeps
    // a pending Redo. A missing or non-finite stored corner never compares equal and is rewritten;
    // only X and Y are compared because LIMMIN/LIMMAX are 2D points.
    let h = &s.doc()?.header;
    if h.point("LIMMIN").map(cadcraft_geom::Vec3::xy) == Some(a) && h.point("LIMMAX").map(cadcraft_geom::Vec3::xy) == Some(b) {
        return ok();
    }
    let d = s.doc_mut()?;
    d.header.set("LIMMIN", cadcraft_doc::HVal::Point(a.to3(0.0)));
    d.header.set("LIMMAX", cadcraft_doc::HVal::Point(b.to3(0.0)));
    ok()
}

/// LIMITS typed or picked: asks for the lower left corner, then the upper right one, each with
/// the current corner as its default (Enter keeps it).
#[derive(Default)]
struct LimitsM {
    lower: Option<cadcraft_geom::Vec2>,
}

impl LimitsM {
    /// The current LIMMIN (before the lower corner is given) or LIMMAX (after). A corner a file
    /// stored as a non-finite number reads as the default, so Enter never keeps it.
    fn current(&self, s: &Session) -> cadcraft_geom::Vec2 {
        let (name, fallback) = if self.lower.is_none() { ("LIMMIN", (0.0, 0.0)) } else { ("LIMMAX", (12.0, 9.0)) };
        let stored = s.doc().ok().and_then(|d| d.header.point(name)).map(|p| cadcraft_geom::Vec2::new(p.x, p.y));
        stored.filter(|p| p.is_finite()).unwrap_or(cadcraft_geom::Vec2::new(fallback.0, fallback.1))
    }
}

impl Interactive for LimitsM {
    fn name(&self) -> &'static str {
        "LIMITS"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        // Shown in the UCS typed points are read in, so typing the default gives the corner to the
        // precision shown (Enter keeps the stored corner exactly).
        let cur = s.ucs_point(self.current(s));
        let default = format!("{:.4},{:.4}", cur.x, cur.y);
        match self.lower {
            None => Prompt::new("Specify lower left corner", Accept::POINT).kw(&["ON", "OFF"]).default(default),
            Some(lo) => Prompt::new("Specify upper right corner", Accept::POINT).default(default).corner(lo),
        }
    }
    /// The limits rectangle from the lower left corner to the cursor, once that corner is given.
    fn preview(&self, _s: &Session, cursor: cadcraft_geom::Vec2) -> Vec<EntityKind> {
        match self.lower {
            Some(lo) if cursor.is_finite() => {
                vec![super::helpers::lwpoly(super::helpers::rect_vertices(lo, cursor), true)]
            }
            _ => Vec::new(),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if s.space().is_paper() {
            s.echo(LIMITS_PAPER_SPACE);
            return Ok(Step::Done);
        }
        let (p, from_enter) = match i {
            Input::Cancel => return Ok(Step::Cancel),
            Input::Point(p) => (p, false),
            Input::Enter => (self.current(s), true),
            Input::Keyword(k) if self.lower.is_none() && (k.eq_ignore_ascii_case("ON") || k.eq_ignore_ascii_case("OFF")) => {
                s.echo("Limits checking (ON/OFF) is not supported.");
                return Ok(Step::Done);
            }
            Input::Text(_) | Input::Keyword(_) => {
                s.echo("Requires a point.");
                return Ok(Step::Continue);
            }
            _ => return Ok(Step::Continue),
        };
        if !(p.x.is_finite() && p.y.is_finite()) {
            s.echo("Requires a point.");
            return Ok(Step::Continue);
        }
        match self.lower {
            None => {
                if from_enter {
                    // Enter accepts the corner, so relative input next resolves from it (as a
                    // typed `x,y` already does), with the same Z.
                    s.set_last_point(p);
                }
                self.lower = Some(p);
                Ok(Step::Continue)
            }
            Some(lo) => {
                if !(p.x > lo.x && p.y > lo.y) {
                    s.echo("Upper right corner must be above and to the right of lower left corner.");
                    return Ok(Step::Continue);
                }
                if from_enter {
                    s.set_last_point(p);
                }
                run_limits(s, &json!({ "min": [lo.x, lo.y], "max": [p.x, p.y] }))?;
                Ok(Step::Done)
            }
        }
    }
}

fn style_json(st: &cadcraft_doc::TextStyle, current: &str) -> Value {
    json!({
        "name": st.name,
        "font": st.font,
        "bigFont": st.big_font,
        "height": st.height,
        "widthFactor": st.width_factor,
        "oblique": st.oblique.to_degrees(),
        "backwards": st.backwards,
        "upsideDown": st.upside_down,
        "vertical": st.vertical,
        "annotative": st.annotative,
        "current": st.name.eq_ignore_ascii_case(current),
        "trueType": cadcraft_fonts::TextFont::resolve(&st.font).is_outline(),
    })
}

fn styles_json(d: &cadcraft_doc::Drawing) -> Value {
    let cur = d.header.str("TEXTSTYLE", "Standard");
    json!({ "current": cur, "styles": d.text_styles.iter().map(|t| style_json(t, &cur)).collect::<Vec<_>>() })
}

pub(super) fn run_style(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("style", "`name` is required"))?.trim().to_string();
    if name.is_empty() || name.len() > 255 {
        return Err(bad("style", "bad style name"));
    }
    let d = s.doc_mut()?;
    // As it was (none for a new style), so dimensions are redrawn only when it changes.
    let before = d.text_style(&name).cloned();
    let idx = match d.text_styles.position_by_name(&name) {
        Some(i) => i,
        None => {
            d.text_styles.push(cadcraft_doc::TextStyle { name: name.clone(), ..Default::default() });
            d.text_styles.len() - 1
        }
    };
    let num = |k: &str| p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite());
    if let Some(st) = d.text_styles.get_mut(idx) {
        if let Some(f) = str_param(p, "font").map(str::trim).filter(|f| !f.is_empty()) {
            st.font = f.to_string();
        }
        if let Some(f) = str_param(p, "bigFont") {
            st.big_font = f.to_string();
        }
        if let Some(h) = num("height").filter(|h| *h >= 0.0) {
            st.height = h;
        }
        if let Some(w) = num("widthFactor").filter(|w| *w > 0.0 && *w <= 100.0) {
            st.width_factor = w;
        }
        if let Some(o) = num("oblique").filter(|o| o.abs() <= 85.0) {
            st.oblique = o.to_radians();
        }
        for (k, slot) in [
            ("backwards", &mut st.backwards),
            ("upsideDown", &mut st.upside_down),
            ("vertical", &mut st.vertical),
            ("annotative", &mut st.annotative),
        ] {
            if let Some(b) = p.get(k).and_then(Value::as_bool) {
                *slot = b;
            }
        }
    }
    // Dimensions whose text uses the style drop the geometry they were read with when it
    // changed: their text changes with it. Only making it current keeps that geometry.
    if before.as_ref() != d.text_styles.get(idx) {
        regen_dims_using_text_style(d, &name)?;
        super::table::refit_text_style(d, &name);
    }
    if bool_or(p, "current", true) {
        d.header.set_str("TEXTSTYLE", &name);
    }
    Ok(styles_json(d))
}

fn run_style_list(s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(styles_json(s.doc()?))
}

fn run_style_current(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("style.current", "`name` is required"))?;
    let d = s.doc_mut()?;
    let n = d.text_style(name).map(|t| t.name.clone()).ok_or_else(|| bad("style.current", format!("no text style `{name}`")))?;
    d.header.set_str("TEXTSTYLE", &n);
    ok()
}

/// Text style names used by entities (in model, paper spaces and blocks), dimension,
/// multileader and table styles (their cell styles), and the text of complex linetypes.
pub fn text_styles_in_use(d: &cadcraft_doc::Drawing) -> Vec<String> {
    let mut out: Vec<String> = d.dim_styles.iter().map(|s| s.text_style.clone()).collect();
    out.extend(d.mleader_styles.iter().map(|s| s.text_style.clone()));
    out.extend(d.table_styles.iter().flat_map(|s| s.cell_styles.iter().map(|c| c.text_style.clone())));
    out.extend(d.linetypes.iter().flat_map(|lt| lt.pattern.iter().filter_map(|el| el.style.clone())));
    let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    for st in stores {
        for e in st.iter() {
            out.extend(object_text_styles(e));
        }
    }
    out
}

/// The text styles object `e` names itself, its attributes' and its overrides' included.
pub(in crate::cmd) fn object_text_styles(e: &cadcraft_doc::Entity) -> Vec<String> {
    let mut out: Vec<String> = super::blocks::object_attribs(e).iter().flat_map(attrib_text_styles).collect();
    match &e.kind {
        EntityKind::Text(t) => out.push(t.style.clone()),
        EntityKind::MText(t) => out.push(t.style.clone()),
        EntityKind::ArcText(t) => out.push(t.style.clone()),
        EntityKind::AttDef(a) => out.extend(attrib_text_styles(a)),
        EntityKind::MLeader(m) => out.extend(m.text.iter().map(|t| t.style.clone())),
        // A dimension's own text style (a DIMTXSTY override), which a rename follows too.
        EntityKind::Dimension(dm) => out.extend(
            dm.overrides
                .iter()
                .filter(|(k, _)| cadcraft_doc::DimStyle::field_name(k) == Some("textStyle"))
                .filter_map(|(_, v)| super::blocks::purge::override_name(v)),
        ),
        _ => {}
    }
    out
}

/// The text styles of an attribute or attribute definition, its multiline text included.
fn attrib_text_styles(a: &cadcraft_doc::Attrib) -> impl Iterator<Item = String> + '_ {
    std::iter::once(a.text.style.clone()).chain(a.multiline.iter().map(|m| m.mtext.style.clone()))
}

fn run_style_rename(s: &mut Session, p: &Value) -> Result<Value> {
    let from = str_param(p, "from").ok_or_else(|| bad("style.rename", "`from` is required"))?.to_string();
    let to = str_param(p, "to").map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| bad("style.rename", "`to` is required"))?.to_string();
    super::blocks::refedit::check_rename(s.doc()?, "style.rename", &from)?;
    let d = s.doc_mut()?;
    if from.eq_ignore_ascii_case("Standard") {
        return Err(bad("style.rename", "the Standard style cannot be renamed"));
    }
    if d.text_style(&to).is_some() && !to.eq_ignore_ascii_case(&from) {
        return Err(bad("style.rename", format!("a text style `{to}` already exists")));
    }
    let st = d.text_styles.by_name_mut(&from).ok_or_else(|| bad("style.rename", "no such style"))?;
    st.name = to.clone();
    cadcraft_doc::foreign::Foreign::rename_shared(&mut d.foreign, &["STYLE"], &from, &to);
    // References follow the new name.
    let fix = |n: &mut String| {
        if n.eq_ignore_ascii_case(&from) {
            *n = to.clone();
        }
    };
    if d.header.str("TEXTSTYLE", "Standard").eq_ignore_ascii_case(&from) {
        d.header.set_str("TEXTSTYLE", &to);
    }
    d.dim_styles.iter_mut().for_each(|x| fix(&mut x.text_style));
    d.mleader_styles.iter_mut().for_each(|x| fix(&mut x.text_style));
    let uses = |k: &EntityKind| match k {
        EntityKind::Text(t) => t.style.eq_ignore_ascii_case(&from),
        EntityKind::MText(t) => t.style.eq_ignore_ascii_case(&from),
        EntityKind::ArcText(t) => t.style.eq_ignore_ascii_case(&from),
        EntityKind::AttDef(a) => a.text.style.eq_ignore_ascii_case(&from),
        EntityKind::Insert(i) => i.attribs.iter().any(|a| a.text.style.eq_ignore_ascii_case(&from)),
        EntityKind::MLeader(m) => m.text.iter().any(|t| t.style.eq_ignore_ascii_case(&from)),
        EntityKind::Dimension(dm) => dm.overrides.iter().any(|(k, v)| is_text_style_override(k, v, &from)),
        _ => false,
    };
    let repoint = |k: &mut EntityKind| match k {
        EntityKind::Text(t) => fix(&mut t.style),
        EntityKind::MText(t) => fix(&mut t.style),
        EntityKind::ArcText(t) => fix(&mut t.style),
        EntityKind::AttDef(a) => fix(&mut a.text.style),
        EntityKind::Insert(i) => i.attribs.iter_mut().for_each(|a| fix(&mut a.text.style)),
        EntityKind::MLeader(m) => m.text.iter_mut().for_each(|t| fix(&mut t.style)),
        // A dimension's own text style (a DIMTXSTY override).
        EntityKind::Dimension(dm) => dm.overrides.iter_mut().filter(|(k, v)| is_text_style_override(k, v, &from)).for_each(|(_, v)| *v = json!(to)),
        _ => {}
    };
    let mut hs: Vec<cadcraft_doc::Handle> = d.model.iter().filter(|e| uses(&e.kind)).map(|e| e.handle).collect();
    hs.extend(d.layouts.iter().flat_map(|l| l.entities.iter().filter(|e| uses(&e.kind)).map(|e| e.handle)));
    for h in hs {
        d.modify_entity(h, |e| repoint(&mut e.kind))?;
    }
    // Block definitions too, so their text keeps resolving to the renamed style.
    for block in d.blocks.values_mut() {
        let hs: Vec<cadcraft_doc::Handle> = block.entities.iter().filter(|e| uses(&e.kind)).map(|e| e.handle).collect();
        if !hs.is_empty() {
            let b = std::sync::Arc::make_mut(block);
            for h in hs {
                b.entities.modify(h, |e| repoint(&mut e.kind));
            }
        }
    }
    rename::released(d).iter_mut().for_each(|e| repoint(&mut e.kind));
    Ok(styles_json(d))
}

fn run_style_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("style.delete", "`name` is required"))?.to_string();
    let d = s.doc_mut()?;
    if name.eq_ignore_ascii_case("Standard") {
        return Err(bad("style.delete", "the Standard style cannot be deleted"));
    }
    if d.header.str("TEXTSTYLE", "Standard").eq_ignore_ascii_case(&name) {
        return Err(bad("style.delete", "the current text style cannot be deleted"));
    }
    if text_styles_in_use(d).iter().any(|n| n.eq_ignore_ascii_case(&name)) {
        return Err(bad("style.delete", format!("text style `{name}` is in use")));
    }
    let before = d.text_styles.len();
    d.text_styles.retain(|t| !t.name.eq_ignore_ascii_case(&name));
    if d.text_styles.len() == before {
        return Err(bad("style.delete", format!("no text style `{name}`")));
    }
    Ok(styles_json(d))
}

fn dimstyles_json(d: &cadcraft_doc::Drawing) -> Value {
    json!({ "current": d.header.str("DIMSTYLE", "Standard"), "styles": d.dim_styles.iter().map(|s| s.name.clone()).collect::<Vec<_>>() })
}

fn run_dimstyle(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("dimstyle", "`name` is required"))?.trim().to_string();
    if name.is_empty() || name.len() > 255 {
        return Err(bad("dimstyle", "bad style name"));
    }
    // A new style's name is one -DIMSTYLE takes (no `~`, which its Restore reads as compare, or
    // wildcards); a style read from a file keeps the name it has.
    if s.doc()?.dim_style(&name).is_none() {
        super::dimstyle_cli::check_name(&name).map_err(|_| bad("dimstyle", "bad style name"))?;
    }
    let d = s.doc_mut()?;
    // As it was (none for a new style), so dimensions are redrawn only when it changes.
    let before = d.dim_style(&name).cloned();
    let base = d.dim_style(&d.header.str("DIMSTYLE", "Standard")).cloned().unwrap_or_default();
    let idx = match d.dim_styles.position_by_name(&name) {
        Some(i) => i,
        None => {
            d.dim_styles.push(cadcraft_doc::DimStyle { name: name.clone(), ..base });
            d.dim_styles.len() - 1
        }
    };
    let mut rejected = Vec::new();
    if let (Some(st), Some(src)) = (d.dim_styles.get_mut(idx), p.as_object()) {
        let fields: serde_json::Map<String, Value> =
            src.iter().filter(|(k, _)| !matches!(k.as_str(), "name" | "current")).map(|(k, v)| (k.clone(), v.clone())).collect();
        rejected = st.apply_fields(&fields);
    }
    // Dimensions with the style drop the geometry they were read with when it changed, so they
    // show the edit (as AutoCAD updates every dimension that uses a style; their overrides still
    // win). Only making it current keeps that geometry.
    if before.as_ref() != d.dim_styles.get(idx) {
        regen_dims(d, |dm| dm.style.eq_ignore_ascii_case(&name))?;
    }
    if bool_or(p, "current", true) {
        d.header.set_str("DIMSTYLE", &name);
    }
    // Editing or making the current style current clears the SETVAR overrides.
    if d.header.str("DIMSTYLE", "Standard").eq_ignore_ascii_case(&name) {
        d.sync_dim_vars();
    }
    let mut out = dimstyles_json(d);
    if !rejected.is_empty()
        && let Some(o) = out.as_object_mut()
    {
        o.insert("ignored".into(), json!(rejected.clone()));
        o.insert("message".into(), json!(format!("Ignored invalid value for: {}", rejected.join(", "))));
    }
    Ok(out)
}

fn run_dimstyle_list(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let mut out = dimstyles_json(d);
    if let Some(n) = str_param(p, "name") {
        let st = d.dim_style(n).ok_or_else(|| bad("dimstyle.list", format!("no dimension style `{n}`")))?;
        let vars: serde_json::Map<String, Value> = {
            let v = serde_json::to_value(st).unwrap_or(Value::Null);
            cadcraft_doc::DIMVARS.iter().filter_map(|(var, field)| v.get(*field).map(|x| ((*var).to_string(), x.clone()))).collect()
        };
        if let Some(o) = out.as_object_mut() {
            o.insert("style".into(), serde_json::to_value(st).unwrap_or(Value::Null));
            o.insert("variables".into(), Value::Object(vars));
        }
    }
    Ok(out)
}

fn run_dimstyle_current(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("dimstyle.current", "`name` is required"))?;
    let d = s.doc_mut()?;
    let n = d.dim_style(name).map(|t| t.name.clone()).ok_or_else(|| bad("dimstyle.current", format!("no dimension style `{name}`")))?;
    d.header.set_str("DIMSTYLE", &n);
    d.sync_dim_vars();
    Ok(dimstyles_json(d))
}

/// Dimensions (in model space, layouts and block definitions) that `uses` matches drop the
/// geometry block they were read with, so they are drawn and saved from their style again.
pub(super) fn regen_dims(d: &mut cadcraft_doc::Drawing, uses: impl Fn(&cadcraft_doc::Dimension) -> bool) -> Result<()> {
    let stale = |e: &cadcraft_doc::Entity| matches!(&e.kind, EntityKind::Dimension(dm) if dm.block.is_some() && uses(dm));
    let regen = |e: &mut cadcraft_doc::Entity| {
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.block = None;
        }
    };
    let mut hs: Vec<cadcraft_doc::Handle> = d.model.iter().filter(|e| stale(e)).map(|e| e.handle).collect();
    hs.extend(d.layouts.iter().flat_map(|l| l.entities.iter().filter(|e| stale(e)).map(|e| e.handle)));
    for h in hs {
        d.modify_entity(h, regen)?;
    }
    for block in d.blocks.values_mut() {
        let hs: Vec<cadcraft_doc::Handle> = block.entities.iter().filter(|e| stale(e)).map(|e| e.handle).collect();
        if !hs.is_empty() {
            let b = std::sync::Arc::make_mut(block);
            for h in hs {
                b.entities.modify(h, regen);
            }
        }
    }
    Ok(())
}

/// [`regen_dims`] for the dimensions whose text is drawn with text style `name` (any case).
pub(crate) fn regen_dims_using_text_style(d: &mut cadcraft_doc::Drawing, name: &str) -> Result<()> {
    let text_style_of: std::collections::HashMap<String, String> =
        d.dim_styles.iter().map(|st| (st.name.to_ascii_lowercase(), st.text_style.clone())).collect();
    regen_dims(d, |dm| dim_text_style(dm, &text_style_of).eq_ignore_ascii_case(name))
}

/// The text style a dimension's text is drawn with: its DIMTXSTY override, else its style's
/// (`text_style_of`: lower-case dimension style name → text style).
fn dim_text_style(dm: &cadcraft_doc::Dimension, text_style_of: &std::collections::HashMap<String, String>) -> String {
    let own = dm.overrides.iter().find(|(k, _)| cadcraft_doc::DimStyle::field_name(k) == Some("textStyle")).and_then(|(_, v)| v.as_str());
    own.map(str::to_string).or_else(|| text_style_of.get(&dm.style.to_ascii_lowercase()).cloned()).unwrap_or_else(|| "Standard".into())
}

/// Whether a dimension override `k: v` names text style `style`.
fn is_text_style_override(k: &str, v: &Value, style: &str) -> bool {
    cadcraft_doc::DimStyle::field_name(k) == Some("textStyle") && v.as_str().is_some_and(|n| n.eq_ignore_ascii_case(style))
}

fn dims_using(d: &cadcraft_doc::Drawing, name: &str) -> Vec<(cadcraft_doc::Space, cadcraft_doc::Handle)> {
    let mut out = Vec::new();
    for space in std::iter::once(cadcraft_doc::Space::Model).chain(d.layouts.iter().map(|l| cadcraft_doc::Space::Paper(l.name.clone()))) {
        if let Some(st) = d.space(&space) {
            for e in st.iter() {
                let uses = match &e.kind {
                    EntityKind::Dimension(dm) => dm.style.eq_ignore_ascii_case(name),
                    EntityKind::Leader(l) => l.style.eq_ignore_ascii_case(name),
                    EntityKind::Tolerance(t) => t.style.eq_ignore_ascii_case(name),
                    _ => false,
                };
                if uses {
                    out.push((space.clone(), e.handle));
                }
            }
        }
    }
    out
}

/// Dimensions and leaders inside block definitions that use the style (block name, entity handle).
fn block_dims_using(d: &cadcraft_doc::Drawing, name: &str) -> Vec<(String, cadcraft_doc::Handle)> {
    let mut out = Vec::new();
    for (bname, b) in &d.blocks {
        for e in b.entities.iter() {
            let uses = match &e.kind {
                EntityKind::Dimension(dm) => dm.style.eq_ignore_ascii_case(name),
                EntityKind::Leader(l) => l.style.eq_ignore_ascii_case(name),
                EntityKind::Tolerance(t) => t.style.eq_ignore_ascii_case(name),
                _ => false,
            };
            if uses {
                out.push((bname.clone(), e.handle));
            }
        }
    }
    out
}

fn run_dimstyle_rename(s: &mut Session, p: &Value) -> Result<Value> {
    let from = str_param(p, "from").ok_or_else(|| bad("dimstyle.rename", "`from` is required"))?.to_string();
    let to = str_param(p, "to").map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| bad("dimstyle.rename", "`to` is required"))?.to_string();
    let to = super::dimstyle_cli::check_name(&to).map_err(|_| bad("dimstyle.rename", "bad style name"))?;
    super::blocks::refedit::check_rename(s.doc()?, "dimstyle.rename", &from)?;
    let d = s.doc_mut()?;
    if from.eq_ignore_ascii_case("Standard") {
        return Err(bad("dimstyle.rename", "the Standard style cannot be renamed"));
    }
    if d.dim_style(&to).is_some() && !to.eq_ignore_ascii_case(&from) {
        return Err(bad("dimstyle.rename", format!("a dimension style `{to}` already exists")));
    }
    let st = d.dim_styles.by_name_mut(&from).ok_or_else(|| bad("dimstyle.rename", "no such dimension style"))?;
    st.name = to.clone();
    cadcraft_doc::foreign::Foreign::rename_shared(&mut d.foreign, &["DIMSTYLE"], &from, &to);
    if d.header.str("DIMSTYLE", "Standard").eq_ignore_ascii_case(&from) {
        d.header.set_str("DIMSTYLE", &to);
    }
    for (_, h) in dims_using(d, &from) {
        d.modify_entity(h, |e| match &mut e.kind {
            EntityKind::Dimension(dm) => dm.style = to.clone(),
            EntityKind::Leader(l) => l.style = to.clone(),
            EntityKind::Tolerance(t) => t.style = to.clone(),
            _ => {}
        })?;
    }
    for (bname, h) in block_dims_using(d, &from) {
        if let Some(b) = d.blocks.get_mut(&bname) {
            std::sync::Arc::make_mut(b).entities.modify(h, |e| match &mut e.kind {
                EntityKind::Dimension(dm) => dm.style = to.clone(),
                EntityKind::Leader(l) => l.style = to.clone(),
                _ => {}
            });
        }
    }
    for e in rename::released(d) {
        match &mut e.kind {
            EntityKind::Dimension(dm) if dm.style.eq_ignore_ascii_case(&from) => dm.style = to.clone(),
            EntityKind::Leader(l) if l.style.eq_ignore_ascii_case(&from) => l.style = to.clone(),
            EntityKind::Tolerance(t) if t.style.eq_ignore_ascii_case(&from) => t.style = to.clone(),
            _ => {}
        }
    }
    Ok(dimstyles_json(d))
}

fn run_dimstyle_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("dimstyle.delete", "`name` is required"))?.to_string();
    let d = s.doc_mut()?;
    if name.eq_ignore_ascii_case("Standard") {
        return Err(bad("dimstyle.delete", "the Standard style cannot be deleted"));
    }
    if d.header.str("DIMSTYLE", "Standard").eq_ignore_ascii_case(&name) {
        return Err(bad("dimstyle.delete", "the current dimension style cannot be deleted"));
    }
    if !dims_using(d, &name).is_empty() || !block_dims_using(d, &name).is_empty() {
        return Err(bad("dimstyle.delete", format!("dimension style `{name}` is in use")));
    }
    let before = d.dim_styles.len();
    d.dim_styles.retain(|t| !t.name.eq_ignore_ascii_case(&name));
    if d.dim_styles.len() == before {
        return Err(bad("dimstyle.delete", format!("no dimension style `{name}`")));
    }
    Ok(dimstyles_json(d))
}

/// A dimension's text height, arrow size, overall scale (DIMSCALE) and precision as Properties
/// sets them: per-dimension overrides, as in AutoCAD's Properties palette.
fn dim_overrides(p: &Value) -> Result<serde_json::Map<String, Value>> {
    let mut o = serde_json::Map::new();
    for (key, field, zero_ok) in [("textHeight", "textHeight", false), ("arrowSize", "arrowSize", true), ("dimScale", "scale", false)] {
        if let Some(v) = p.get(key).filter(|v| !v.is_null()) {
            let x = v
                .as_f64()
                .filter(|x| x.is_finite() && (*x > 0.0 || (zero_ok && *x == 0.0)))
                .ok_or_else(|| bad("properties.set", format!("`{key}` must be a positive number")))?;
            o.insert(field.into(), json!(x));
        }
    }
    if let Some(v) = p.get("precision").filter(|v| !v.is_null()) {
        let n = v.as_u64().filter(|n| *n <= 8).ok_or_else(|| bad("properties.set", "`precision` must be 0 to 8 decimal places"))?;
        o.insert("decimals".into(), json!(n));
    }
    Ok(o)
}

/// Per-dimension style overrides (`dimstyle.override`): merge fields, or `clear` them. A dimension
/// on a locked layer, or outside the working set of a reference edited in place, is left as it is
/// and counted in `locked`. Leaders among the targets are passed over and not counted.
pub(super) fn dim_override(s: &mut Session, p: &Value) -> Result<Value> {
    override_styles(s, p, false)
}

/// [`dim_override`] for DIMOVERRIDE and its clear, which take leaders too: they have a dimension
/// style and overrides of their own.
pub(super) fn dim_and_leader_override(s: &mut Session, p: &Value) -> Result<Value> {
    override_styles(s, p, true)
}

fn override_styles(s: &mut Session, p: &Value, leaders: bool) -> Result<Value> {
    let all = targets(s, p)?;
    // A handle that names no object is an error here, as it was when every target was written to
    // (the split passes over what is no dimension, or leader, and would pass over this too).
    let d = s.doc()?;
    if let Some(h) = all.iter().copied().find(|h| d.entity(*h).is_none()) {
        return Err(cadcraft_doc::DocError::NoEntity(h).into());
    }
    let (hs, left_out) = if leaders { LeftOut::split_dimensions_and_leaders(s, all)? } else { LeftOut::split_dimensions(s, all)? };
    let clear = bool_or(p, "clear", false);
    let mut fields: serde_json::Map<String, Value> = p
        .as_object()
        .map(|o| o.iter().filter(|(k, _)| !matches!(k.as_str(), "handles" | "handle" | "clear")).map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    // Whether a style is annotative is the style's alone: no object overrides it, as in
    // `properties.set` and `dimstyle.overrides`.
    let mut rejected: Vec<String> = fields.keys().filter(|k| cadcraft_doc::DimStyle::field_name(k) == Some("annotative")).cloned().collect();
    fields.retain(|k, _| cadcraft_doc::DimStyle::field_name(k) != Some("annotative"));
    // Validate against a scratch style; store canonical field names.
    let mut scratch = cadcraft_doc::DimStyle::default();
    rejected.extend(scratch.apply_fields(&fields));
    // Looked up once per key: one variable may come in many spellings, all refused together.
    let refused: std::collections::HashSet<&String> = rejected.iter().collect();
    let good: serde_json::Map<String, Value> = fields
        .iter()
        .filter(|(k, _)| !refused.contains(k))
        .filter_map(|(k, v)| cadcraft_doc::DimStyle::field_name(k).map(|f| (f.to_string(), v.clone())))
        .collect();
    if !clear && good.is_empty() {
        return Err(bad("dimoverride", format!("no valid dimension variables given (ignored: {})", rejected.join(", "))));
    }
    let mut n = 0;
    // With nothing to change the drawing is not touched: taking it for writing alone makes
    // an undo step, and that drops what could be redone.
    if !hs.is_empty() {
        let d = s.doc_mut()?;
        for h in &hs {
            d.modify_entity(*h, |e| match &mut e.kind {
                EntityKind::Dimension(dm) => {
                    if clear {
                        dm.overrides.clear();
                    }
                    for (k, v) in &good {
                        dm.overrides.insert(k.clone(), v.clone());
                    }
                    if good.contains_key("textInside") {
                        crate::cmd::annotate::forget_text_inside(dm);
                    }
                    dm.block = None;
                    n += 1;
                }
                EntityKind::Leader(l) => {
                    if clear {
                        l.overrides.clear();
                    }
                    for (k, v) in &good {
                        set::replace_override(&mut l.overrides, k, v.clone());
                    }
                    n += 1;
                }
                _ => {}
            })?;
        }
    }
    let mut r = json!({ "changed": n, "ignored": rejected });
    left_out.add_to(&mut r, n);
    Ok(r)
}

fn run_tablestyle(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(name) = str_param(p, "name").map(str::trim).filter(|n| !n.is_empty()) {
        let d = s.doc()?;
        let idx = d.table_styles.iter().position(|t| t.name.eq_ignore_ascii_case(name));
        let before = idx.map(|i| d.table_styles[i].clone()).unwrap_or_else(|| TableStyle { name: name.to_string(), ..Default::default() });
        let mut next = before.clone();
        if let Some(h) = p.get("textHeight").and_then(Value::as_f64).filter(|h| h.is_finite() && *h > 0.0) {
            next.text_height = h;
        }
        if let Some(m) = p.get("margin").and_then(Value::as_f64).filter(|h| h.is_finite() && *h >= 0.0) {
            next.margin = m;
        }
        if let Some(b) = p.get("title").and_then(Value::as_bool) {
            next.title = b;
        }
        if let Some(b) = p.get("header").and_then(Value::as_bool) {
            next.header = b;
        }
        let cell_style = super::table::tablestyle_cell_style(&mut next, p)?;
        let current = bool_or(p, "current", true) && !d.header.str("CTABLESTYLE", "Standard").eq_ignore_ascii_case(name);
        super::table::restyle_tables(s, idx, before, next, cell_style, current.then_some(name))?;
    }
    let d = s.doc()?;
    Ok(json!({ "current": d.header.str("CTABLESTYLE", "Standard"), "styles": serde_json::to_value(&d.table_styles).unwrap_or(Value::Null) }))
}

fn run_mleaderstyle(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc_mut()?;
    if let Some(name) = str_param(p, "name").map(str::trim).filter(|n| !n.is_empty()) {
        let idx = match d.mleader_styles.iter().position(|t| t.name.eq_ignore_ascii_case(name)) {
            Some(i) => i,
            None => {
                d.mleader_styles.push(cadcraft_doc::MLeaderStyle { name: name.to_string(), ..Default::default() });
                d.mleader_styles.len() - 1
            }
        };
        if let Some(st) = d.mleader_styles.get_mut(idx) {
            let num = |k: &str| p.get(k).and_then(Value::as_f64).filter(|h| h.is_finite() && *h >= 0.0);
            if let Some(v) = num("arrowSize") {
                st.arrow_size = v;
            }
            if let Some(v) = num("textHeight").filter(|v| *v > 0.0) {
                st.text_height = v;
            }
            if let Some(v) = num("landingGap") {
                st.landing_gap = v;
            }
            if let Some(v) = num("dogleg") {
                st.dogleg = v;
            }
            if let Some(t) = str_param(p, "textStyle") {
                st.text_style = t.to_string();
            }
            if let Some(a) = p.get("annotative").and_then(Value::as_bool) {
                st.annotative = a;
            }
        }
        if bool_or(p, "current", true) {
            d.header.set_str("CMLEADERSTYLE", name);
        }
    }
    Ok(json!({ "current": d.header.str("CMLEADERSTYLE", "Standard"), "styles": serde_json::to_value(&d.mleader_styles).unwrap_or(Value::Null) }))
}

fn run_ptype(s: &mut Session, p: &Value) -> Result<Value> {
    // PDMODE is a shape 0..=4 plus 32 (circle) and/or 64 (square).
    let mode = match p.get("pdmode") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_i64().filter(|m| (0..=100).contains(m) && m & !96 <= 4).ok_or_else(|| bad("ddptype", "`pdmode` must be 0..4, plus 32 and/or 64"))?,
        ),
    };
    // Taking write access alone records an Undo step, even if the values are unchanged.
    let header = &s.doc()?.header;
    let mode = mode.filter(|&m| m != header.i64("PDMODE", 0));
    let size = p.get("pdsize").and_then(Value::as_f64).filter(|&z| z != header.f64("PDSIZE", 0.0));
    if mode.is_none() && size.is_none() {
        return ok();
    }
    let d = s.doc_mut()?;
    if let Some(m) = mode {
        d.header.set_i64("PDMODE", m);
    }
    if let Some(z) = size {
        d.header.set_f64("PDSIZE", z);
    }
    ok()
}

fn run_rename(s: &mut Session, p: &Value) -> Result<Value> {
    let table = str_param(p, "table").unwrap_or("layer").to_ascii_lowercase();
    let from = str_param(p, "from").ok_or_else(|| bad("rename", "`from` is required"))?.to_string();
    let to = str_param(p, "to").ok_or_else(|| bad("rename", "`to` is required"))?.to_string();
    super::blocks::refedit::check_rename(s.doc()?, "rename", &from)?;
    match table.as_str() {
        "layer" => {
            // The command body, not `execute`: RENAME records the one undo step.
            let set = find_command("layer.set").ok_or_else(|| bad("rename", "no layer.set command"))?;
            (set.run)(s, &json!({ "name": from, "newName": to }))?;
        }
        "block" => rename::block(s, &from, &to)?,
        "material" | "materials" => rename::material(s, &from, &to)?,
        "plotstyle" | "plotstyles" => rename::plotstyle(s, &from, &to)?,
        "mleaderstyle" | "multileaderstyle" => rename::simple(s, "mleaderstyle", &from, &to)?,
        "tablestyle" | "view" | "ucs" | "vport" => rename::simple(s, &table, &from, &to)?,
        "style" | "textstyle" => {
            run_style_rename(s, &json!({ "from": from, "to": to }))?;
        }
        "dimstyle" => {
            run_dimstyle_rename(s, &json!({ "from": from, "to": to }))?;
        }
        "linetype" | "ltype" => {
            // Stored trimmed, as -RENAME types it: lookups compare names untrimmed.
            let to = to.trim().to_string();
            if !rename::valid_name(&to) || to.chars().any(char::is_control) {
                return Err(bad("rename", format!("`{to}` is not a valid linetype name")));
            }
            let d = s.doc()?;
            if ["ByBlock", "ByLayer", "Continuous"].iter().any(|n| from.eq_ignore_ascii_case(n)) {
                return Err(bad("rename", format!("the {from} linetype cannot be renamed")));
            }
            let old = d.linetype(&from).ok_or_else(|| bad("rename", "no such linetype"))?;
            if ["ByBlock", "ByLayer", "Continuous"].iter().any(|n| to.eq_ignore_ascii_case(n))
                || d.linetypes.colliding_on_rename(&old.name, &to).is_some()
            {
                return Err(bad("rename", format!("a linetype `{to}` already exists")));
            }
            if old.name == to {
                return ok();
            }
            let d = s.doc_mut()?;
            let st = d.linetypes.by_name_mut(&from).ok_or_else(|| bad("rename", "no such linetype"))?;
            st.name = to.clone();
            cadcraft_doc::foreign::Foreign::rename_shared(&mut d.foreign, &["LTYPE"], &from, &to);
            rename::linetype_uses(d, &from, &to)?;
            d.rename_proxy_linetype(&from, &to);
        }
        _ => return Err(bad("rename", "unsupported table")),
    }
    ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn properties_set_rejects_out_of_range_colour() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [50, 0]] })).unwrap();
        let h = s.doc().unwrap().model.last().unwrap().handle.hex();
        s.execute("properties.set", &json!({ "handles": [h], "color": 1 })).unwrap();
        let col = |s: &Session| s.doc().unwrap().model.last().unwrap().common.color;
        for bad in [300, -5, 257] {
            let e = s.execute("properties.set", &json!({ "handles": [h], "color": bad })).unwrap_err();
            assert!(e.to_string().contains("bad colour"), "{e}");
            assert_eq!(col(&s), Color::Index(1));
        }
        s.execute("properties.set", &json!({ "handles": [h], "color": 256 })).unwrap();
        assert_eq!(col(&s), Color::ByLayer);
        s.execute("properties.set", &json!({ "handles": [h], "color": 0 })).unwrap();
        assert_eq!(col(&s), Color::ByBlock);
    }

    /// A saved layer state follows a renamed linetype: restoring it gave the layer the old name,
    /// which the drawing no longer had.
    #[test]
    fn a_layer_state_follows_a_renamed_linetype() {
        let mut s = Session::new();
        s.execute("linetype", &json!({ "load": "DASHED" })).unwrap();
        s.execute("layer.new", &json!({ "name": "GUIDE", "linetype": "DASHED" })).unwrap();
        s.execute("layerstate.save", &json!({ "name": "S" })).unwrap();
        s.execute("layer.set", &json!({ "name": "GUIDE", "linetype": "Continuous" })).unwrap();
        s.execute("rename", &json!({ "table": "linetype", "from": "dashed", "to": "TIRETS" })).unwrap();
        s.execute("layerstate.restore", &json!({ "name": "S" })).unwrap();
        assert_eq!(s.doc().unwrap().layer("GUIDE").unwrap().linetype, "TIRETS");
        for _ in 0..2 {
            s.execute("undo", &json!({})).unwrap();
        }
        s.execute("layerstate.restore", &json!({ "name": "S" })).unwrap();
        assert_eq!(s.doc().unwrap().layer("GUIDE").unwrap().linetype, "DASHED", "undo takes the state back too");
    }

    #[test]
    fn rename_linetype_rejects_invalid_names() {
        let mut s = Session::new();
        s.execute("linetype", &json!({ "load": "DASHED" })).unwrap();
        for to in ["", "  ", "A;B", "A|B", "*X"] {
            let r = s.execute("rename", &json!({ "table": "linetype", "from": "DASHED", "to": to }));
            assert!(r.is_err(), "renamed DASHED to {to:?}: {r:?}");
            assert!(s.doc().unwrap().linetype("DASHED").is_some());
        }
        s.execute("rename", &json!({ "table": "linetype", "from": "DASHED", "to": " DASH2 " })).unwrap();
        assert!(s.doc().unwrap().linetype("DASH2").is_some());
    }

    #[test]
    fn linetype_manager_edits_simple_patterns_and_preserves_complex_ones() {
        let mut s = Session::new();
        s.execute("linetype", &json!({"define":{"name":"CUSTOM","pattern":[10,-5,0]}})).unwrap();
        s.execute("linetype", &json!({"define":{"name":"CUSTOM","replace":true,"pattern":[20,-3]}})).unwrap();
        let custom = s.doc().unwrap().linetype("CUSTOM").unwrap();
        assert_eq!(custom.pattern.iter().map(|e| e.length).collect::<Vec<_>>(), [20.0, -3.0]);
        s.execute("linetype", &json!({"load":"FENCELINE1"})).unwrap();
        let original = s.doc().unwrap().linetype("FENCELINE1").unwrap().pattern.clone();
        s.execute("linetype", &json!({"define":{"name":"FENCELINE1","replace":true,"description":"Fence"}})).unwrap();
        let fence = s.doc().unwrap().linetype("FENCELINE1").unwrap();
        assert_eq!(fence.description, "Fence");
        assert_eq!(fence.pattern, original);
        s.execute("linetype", &json!({"rename":{"from":"CUSTOM","to":"CUSTOM2"}})).unwrap();
        s.execute("linetype", &json!({"delete":"CUSTOM2"})).unwrap();
        assert!(s.doc().unwrap().linetype("CUSTOM2").is_none());
        s.undo().unwrap();
        assert!(s.doc().unwrap().linetype("CUSTOM2").is_some());
        s.redo().unwrap();
        assert!(s.doc().unwrap().linetype("CUSTOM2").is_none());
    }

    #[test]
    fn linetype_manager_rejections_preserve_drawing_and_redo() {
        let mut s = Session::new();
        s.execute("linetype", &json!({"load":"FENCELINE1"})).unwrap();
        s.execute("linetype", &json!({"load":"DASHED"})).unwrap();
        s.execute("layer.new", &json!({"name":"GUIDE","linetype":"DASHED"})).unwrap();
        s.execute("layerstate.save", &json!({"name":"S"})).unwrap();
        s.execute("layer.set", &json!({"name":"GUIDE","linetype":"Continuous"})).unwrap();
        s.execute("linetype", &json!({"define":{"name":"REDO_ME","pattern":[2,-1]}})).unwrap();
        assert!(s.undo().unwrap().is_some());
        let before = s.doc().unwrap().clone();
        for params in [
            json!({"define":{"name":"DASHED","pattern":[1,-1]}}),
            json!({"define":{"name":"MISSING","replace":true,"pattern":[1,-1]}}),
            json!({"define":{"name":"MISSING","description":"No pattern"}}),
            json!({"define":{"name":"FENCELINE1","replace":true,"pattern":[2,-1]}}),
            json!({"define":{"name":"Continuous","pattern":[1,-1]}}),
            json!({"define":{"name":"INVALID","pattern":[-2,-1]}}),
            json!({"delete":"DASHED"}),
            json!({"delete":"Continuous"}),
            json!({"delete":"*"}),
            json!({"rename":{"from":"DASHED","to":"OLD"}}),
            json!({"rename":{"from":"FENCELINE1","to":"Continuous"}}),
            json!({"load":"MISSING"}),
            json!({"load":"DOT","current":"MISSING"}),
            json!({"text":"*OTHER,Other\nA,1,-1\n","current":"MISSING"}),
        ] {
            assert!(s.execute("linetype", &params).is_err(), "{params}");
            assert_eq!(s.doc().unwrap(), &before, "{params}");
        }
        // Read-only and no-op loads must not consume the outstanding redo step either.
        s.execute("linetype", &json!({})).unwrap();
        s.execute("linetype", &json!({"load":"DASHED"})).unwrap();
        s.execute("linetype", &json!({"text":"*DASHED,Other\nA,1,-1\n"})).unwrap();
        assert!(s.redo().unwrap().is_some());
        assert!(s.doc().unwrap().linetype("REDO_ME").is_some());
    }

    #[test]
    fn linetype_manager_purge_ignores_deleted_layers_in_saved_copies() {
        let mut s = Session::new();
        s.execute("linetype", &json!({"load":"DASHED"})).unwrap();
        s.execute("layer.new", &json!({"name":"GUIDE","linetype":"DASHED"})).unwrap();
        s.execute("layerstate.save", &json!({"name":"S"})).unwrap();
        s.execute("layer.current", &json!({"name":"GUIDE"})).unwrap();
        s.execute("layer.current", &json!({"name":"0"})).unwrap();
        assert!(s.execute("linetype", &json!({"delete":"DASHED"})).is_err());
        s.execute("purge", &json!({"type":"all"})).unwrap();
        assert!(s.doc().unwrap().layer("GUIDE").is_none());
        assert!(s.doc().unwrap().linetype("DASHED").is_none());
    }

    #[test]
    fn linetype_replace_changes_the_record_it_names_when_a_padded_twin_exists() {
        let mut s = Session::new();
        let d = s.doc_mut().unwrap();
        d.linetypes.push(cadcraft_doc::Linetype::simple("Gap", "plain", &[2.0, -1.0]));
        d.linetypes.push(cadcraft_doc::Linetype::simple(" Gap ", "padded", &[2.0, -1.0]));
        let plain = s.doc().unwrap().linetypes.iter().find(|t| t.name == "Gap").unwrap().clone();
        s.execute("linetype", &json!({"define":{"name":" Gap ","replace":true,"description":"changed"}})).unwrap();
        let d = s.doc().unwrap();
        assert_eq!(d.linetypes.iter().find(|t| t.name == " Gap ").unwrap().description, "changed");
        assert_eq!(d.linetypes.iter().find(|t| t.name == "Gap").unwrap(), &plain);
    }

    #[test]
    fn linetype_manager_ignores_the_layiso_copy_as_a_use() {
        let mut s = Session::new();
        s.execute("linetype", &json!({"load":"DASHED"})).unwrap();
        s.execute("layer.new", &json!({"name":"GUIDE","linetype":"DASHED"})).unwrap();
        s.execute("line", &json!({"points":[[0,0],[10,0]]})).unwrap();
        let h = s.doc().unwrap().model.last().unwrap().handle.hex();
        s.execute("layiso", &json!({"handles":[h]})).unwrap();
        s.execute("layuniso", &json!({})).unwrap();
        s.execute("layer.set", &json!({"name":"GUIDE","linetype":"Continuous"})).unwrap();
        // Still named by the copy LAYERP restores from.
        assert!(s.execute("linetype", &json!({"delete":"DASHED"})).is_err());
        s.execute("layer.set", &json!({"name":"GUIDE","description":"later"})).unwrap();
        // The LAYISO copy still names it, but LAYUNISO gives no layer a linetype back.
        assert!(s.doc().unwrap().header.str("CADCRAFT_LAYISO", "").contains("DASHED"));
        s.execute("linetype", &json!({"delete":"DASHED"})).unwrap();
        assert!(s.doc().unwrap().linetype("DASHED").is_none());
    }

    #[test]
    fn linetype_manager_removes_purged_references_from_all_saved_layers() {
        for mode in ["manager", "purge", "wblock"] {
            let mut s = Session::new();
            s.execute("linetype", &json!({"load":"DASHED"})).unwrap();
            s.execute("layer.new", &json!({"name":"GUIDE","linetype":"DASHED","locked":true})).unwrap();
            s.execute("layerstate.save", &json!({"name":"S"})).unwrap();
            s.execute("line", &json!({"points":[[0,0],[10,0]]})).unwrap();
            let h = s.doc().unwrap().model.last().unwrap().handle.hex();
            s.execute("layiso", &json!({"handles":[h]})).unwrap();
            match mode {
                "manager" => {
                    s.execute("layer.delete", &json!({"name":"GUIDE"})).unwrap();
                    s.execute("linetype", &json!({"delete":"DASHED"})).unwrap();
                    s.undo().unwrap();
                    assert!(s.doc().unwrap().linetype("DASHED").is_some());
                    assert_eq!(s.doc().unwrap().layer_states[0].layers.iter().find(|l| l.name == "GUIDE").unwrap().linetype, "DASHED");
                    s.redo().unwrap();
                }
                "purge" => {
                    s.execute("purge", &json!({"type":"all"})).unwrap();
                }
                _ => super::super::blocks::purge::purge_unused(s.doc_mut().unwrap()),
            }
            assert!(s.doc().unwrap().layer("GUIDE").is_none(), "{mode}");
            assert!(s.doc().unwrap().linetype("DASHED").is_none(), "{mode}");
            for copy in ["CADCRAFT_LAYERP", "CADCRAFT_LAYISO"] {
                assert!(!s.doc().unwrap().header.str(copy, "").contains("DASHED"), "{mode}: {copy}");
            }
            s.execute("layer.new", &json!({"name":"guide"})).unwrap();
            for restore in ["layerp", "layerstate.restore", "layuniso"] {
                s.execute(restore, &json!({"name":"S"})).unwrap();
                let d = s.doc().unwrap();
                let layer = d.layer("GUIDE").unwrap();
                assert!(d.linetype(&layer.linetype).is_some(), "{mode}: {restore}");
                // Deleting or purging a layer drops it from the LAYERP copy too, so the new layer keeps its own settings.
                let locked = !(restore == "layerp" && mode != "wblock");
                assert_eq!(layer.locked, locked, "unrelated saved settings survive: {mode}: {restore}");
            }
        }
    }

    #[test]
    fn linetype_manager_protects_dimension_style_names_with_whitespace() {
        let mut s = Session::new();
        for name in ["CUSTOM_DIM", "CUSTOM_EXT1", "CUSTOM_EXT2", "CUSTOM_VAR"] {
            s.execute("linetype", &json!({"define":{"name":name,"pattern":[2,-1]}})).unwrap();
        }
        let d = s.doc_mut().unwrap();
        d.dim_styles[0].dim_linetype = " CUSTOM_DIM ".into();
        d.dim_styles[0].ext_linetype1 = " CUSTOM_EXT1 ".into();
        d.dim_styles[0].ext_linetype2 = " CUSTOM_EXT2 ".into();
        d.header.set_str("DIMLTYPE", " CUSTOM_VAR ");
        s.execute("linetype", &json!({"define":{"name":"CUSTOM_ML","pattern":[2,-1]}})).unwrap();
        let d = s.doc_mut().unwrap();
        d.mline_styles.push(cadcraft_doc::MLineStyle {
            name: "PADDED".into(),
            elements: vec![cadcraft_doc::MLineElement { linetype: " CUSTOM_ML ".into(), ..Default::default() }],
            ..Default::default()
        });
        for name in ["CUSTOM_DIM", "CUSTOM_EXT1", "CUSTOM_EXT2", "CUSTOM_VAR", "CUSTOM_ML"] {
            let before = s.doc().unwrap().clone();
            assert!(s.execute("linetype", &json!({"delete":name})).is_err(), "{name}");
            assert!(s.execute("linetype", &json!({"rename":{"from":name,"to":"FREE"}})).is_err(), "{name}");
            assert_eq!(s.doc().unwrap(), &before);
        }
        s.execute("purge", &json!({"type":"linetypes"})).unwrap();
        for name in ["CUSTOM_DIM", "CUSTOM_EXT1", "CUSTOM_EXT2", "CUSTOM_VAR", "CUSTOM_ML"] {
            assert!(s.doc().unwrap().linetype(name).is_some(), "{name}");
        }
    }

    #[test]
    fn linetype_manager_protects_dimension_variables_and_plot_styles() {
        let mut s = Session::new();
        for (var, name) in [("DIMLTYPE", "CUSTOM_DIM"), ("DIMLTEX1", "CUSTOM_EXT1"), ("DIMLTEX2", "CUSTOM_EXT2")] {
            s.execute("linetype", &json!({"define":{"name":name,"pattern":[2,-1]}})).unwrap();
            s.execute("setvar", &json!({"name":var,"value":name})).unwrap();
        }
        s.execute("linetype", &json!({"define":{"name":"CUSTOM_PLOT","pattern":[2,-1]}})).unwrap();
        s.doc_mut().unwrap().plot_style_tables.push(cadcraft_doc::PlotStyleTable::named(
            "Custom.stb",
            "",
            vec![cadcraft_doc::PlotStyle { name: "Special".into(), linetype: Some("CUSTOM_PLOT".into()), ..Default::default() }],
        ));
        for name in ["CUSTOM_DIM", "CUSTOM_EXT1", "CUSTOM_EXT2", "CUSTOM_PLOT"] {
            let before = s.doc().unwrap().clone();
            assert!(s.execute("linetype", &json!({"delete":name})).is_err());
            assert!(s.execute("linetype", &json!({"rename":{"from":name,"to":"FREE"}})).is_err());
            assert_eq!(s.doc().unwrap(), &before);
        }
        s.execute("purge", &json!({"type":"linetypes"})).unwrap();
        for name in ["CUSTOM_DIM", "CUSTOM_EXT1", "CUSTOM_EXT2", "CUSTOM_PLOT"] {
            assert!(s.doc().unwrap().linetype(name).is_some(), "{name}");
        }
    }

    #[test]
    fn linetype_manager_rejects_unicode_name_collisions_without_losing_redo() {
        let mut s = Session::new();
        for name in ["Étage", "CUSTOM", "REDO_ME"] {
            s.execute("linetype", &json!({"define":{"name":name,"pattern":[2,-1]}})).unwrap();
        }
        s.undo().unwrap();
        let before = s.doc().unwrap().clone();
        assert!(s.execute("linetype", &json!({"define":{"name":"étage","pattern":[2,-1]}})).is_err());
        assert!(s.execute("linetype", &json!({"rename":{"from":"CUSTOM","to":"étage"}})).is_err());
        assert_eq!(s.doc().unwrap(), &before);
        assert!(s.redo().unwrap().is_some());
        s.execute("linetype", &json!({"rename":{"from":"Étage","to":"étage"}})).unwrap();
        assert!(s.doc().unwrap().linetype("étage").is_some());
    }

    #[test]
    fn linetype_manager_unchanged_reload_keeps_redo() {
        let mut s = Session::new();
        let text = "*CUSTOM,Custom\nA,2,-1\n";
        s.execute("linetype", &json!({"text":text})).unwrap();
        s.execute("linetype", &json!({"define":{"name":"REDO_ME","pattern":[2,-1]}})).unwrap();
        s.undo().unwrap();
        let before = s.doc().unwrap().clone();
        let result = s.execute("linetype", &json!({"text":text,"reload":true})).unwrap();
        assert_eq!(result["reloaded"], json!(["CUSTOM"]));
        assert_eq!(s.doc().unwrap(), &before);
        assert!(s.redo().unwrap().is_some());
    }

    #[test]
    fn properties_set_rejects_unloaded_linetype() {
        let mut s = Session::new();
        s.execute("linetype", &json!({ "load": "DASHED" })).unwrap();
        s.execute("line", &json!({ "points": [[0, 0], [50, 0]] })).unwrap();
        let h = s.doc().unwrap().model.last().unwrap().handle.hex();
        s.execute("properties.set", &json!({ "handles": [h], "linetype": "DASHED" })).unwrap();
        assert!(s.execute("properties.set", &json!({ "handles": [h], "linetype": "NOPE" })).is_err());
        let lt = |s: &Session| s.doc().unwrap().model.last().unwrap().common.linetype.clone();
        assert_eq!(lt(&s), "DASHED");
        for ok in ["ByBlock", "ByLayer"] {
            s.execute("properties.set", &json!({ "handles": [h], "linetype": ok })).unwrap();
            assert_eq!(lt(&s), ok);
        }
    }
}
