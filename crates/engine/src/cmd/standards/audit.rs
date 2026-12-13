//! CAD Standards auditing and undoable auto-fixing (`CHECKSTANDARDS`).

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use cadcraft_color::Color;
use cadcraft_doc::{DimStyle, Drawing, Entity, EntityStore, Layer, Linetype, Lineweight, TextStyle, Transparency};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::bad;
use super::super::layer::merge::xref_layer;
use super::{LoadedStandard, MAX_OFFENDER_HANDLES, MAX_STANDARDS, load_standard_drawings, path_list_param, strict_bool, string_array_param};
use crate::{Result, Session};

const TOL: f64 = 1e-9;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Category {
    Layers,
    TextStyles,
    DimStyles,
    Linetypes,
}

impl Category {
    fn parse_list(cmd: &str, p: &Value) -> Result<Vec<Category>> {
        let Some(val) = p.get("categories").filter(|v| !v.is_null()) else {
            return Ok(vec![Self::Layers, Self::TextStyles, Self::DimStyles, Self::Linetypes]);
        };
        let arr = val.as_array().ok_or_else(|| bad(cmd, "`categories` must be an array of strings"))?;
        if arr.len() > 16 {
            return Err(bad(cmd, "`categories` has too many entries"));
        }
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let s = item.as_str().ok_or_else(|| bad(cmd, "`categories` items must be strings"))?;
            let cat = match s.trim().to_ascii_lowercase().as_str() {
                "layers" => Self::Layers,
                "textstyles" | "text_styles" => Self::TextStyles,
                "dimstyles" | "dim_styles" => Self::DimStyles,
                "linetypes" => Self::Linetypes,
                other => return Err(bad(cmd, format!("unknown category `{other}` (use layers, textStyles, dimStyles, or linetypes)"))),
            };
            if !out.contains(&cat) {
                out.push(cat);
            }
        }
        Ok(out)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum ViolationKind {
    PropertyMismatch,
    NonStandardName,
    EntityOverride,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FieldDiff {
    pub field: String,
    pub actual: String,
    pub expected: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Violation {
    pub id: String,
    pub kind: ViolationKind,
    pub category: String,
    pub name: String,
    pub fixable: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub differences: Vec<FieldDiff>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub handles: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct AuditSummary {
    total: usize,
    fixable: usize,
    non_standard: usize,
    overrides: usize,
    fixed: usize,
    ignored: usize,
}

pub(super) struct StandardTables {
    pub layers: BTreeMap<String, Layer>,
    pub text_styles: BTreeMap<String, TextStyle>,
    pub dim_styles: BTreeMap<String, DimStyle>,
    pub linetypes: BTreeMap<String, Linetype>,
}

pub(super) fn merge_standard_tables(standards: &[LoadedStandard]) -> StandardTables {
    let mut tables =
        StandardTables { layers: BTreeMap::new(), text_styles: BTreeMap::new(), dim_styles: BTreeMap::new(), linetypes: BTreeMap::new() };
    for std in standards {
        for layer in &std.drawing.layers {
            if !xref_layer(&layer.name) {
                tables.layers.entry(layer.name.to_ascii_lowercase()).or_insert_with(|| layer.clone());
            }
        }
        for ts in &std.drawing.text_styles {
            if !xref_layer(&ts.name) {
                tables.text_styles.entry(ts.name.to_ascii_lowercase()).or_insert_with(|| ts.clone());
            }
        }
        for ds in &std.drawing.dim_styles {
            if !xref_layer(&ds.name) {
                tables.dim_styles.entry(ds.name.to_ascii_lowercase()).or_insert_with(|| ds.clone());
            }
        }
        for lt in &std.drawing.linetypes {
            if !xref_layer(&lt.name) && !builtin_linetype(&lt.name) {
                tables.linetypes.entry(lt.name.to_ascii_lowercase()).or_insert_with(|| lt.clone());
            }
        }
    }
    tables
}

struct CheckOptions {
    categories: Vec<Category>,
    check_by_layer: bool,
    check_non_standard: bool,
    fix: bool,
    fix_ids: HashSet<String>,
    ignore_ids: HashSet<String>,
}

impl CheckOptions {
    fn parse(cmd: &str, p: &Value) -> Result<Self> {
        let categories = Category::parse_list(cmd, p)?;
        let check_by_layer = strict_bool(cmd, p, "checkByLayer", false)?;
        let check_non_standard = strict_bool(cmd, p, "checkNonStandard", true)?;
        let fix = strict_bool(cmd, p, "fix", false)?;
        let fix_ids = string_array_param(cmd, p, "fixIds", 10_000)?.into_iter().map(|s| s.to_ascii_lowercase()).collect();
        let ignore_ids = string_array_param(cmd, p, "ignoreIds", 10_000)?.into_iter().map(|s| s.to_ascii_lowercase()).collect();
        Ok(Self { categories, check_by_layer, check_non_standard, fix, fix_ids, ignore_ids })
    }
}

pub(super) fn run_checkstandards(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "checkstandards";
    let opts = CheckOptions::parse(cmd, p)?;
    let explicit_paths = path_list_param(cmd, p, "standards", "standards")?;
    let st = s.state()?;
    let std_paths = if explicit_paths.is_empty() { st.standards.clone() } else { explicit_paths };
    if std_paths.is_empty() {
        return Err(bad(cmd, "no standards files attached or provided (use STANDARDS or pass `standards`)"));
    }
    if std_paths.len() > MAX_STANDARDS {
        return Err(bad(cmd, format!("at most {MAX_STANDARDS} standards files allowed")));
    }

    let loaded = load_standard_drawings(cmd, st.path.as_deref(), &std_paths)?;
    let tables = merge_standard_tables(&loaded);
    let initial = collect_violations(s.doc()?, &tables, &opts);

    let (active, ignored) = split_ignored(initial, &opts.ignore_ids);
    let mut fixed_ids = Vec::new();
    let wants_fix = opts.fix || !opts.fix_ids.is_empty();

    let remaining = if wants_fix {
        let selected: Vec<Violation> =
            active.iter().filter(|v| v.fixable && (opts.fix || opts.fix_ids.contains(&v.id.to_ascii_lowercase()))).cloned().collect();
        if selected.is_empty() {
            active
        } else {
            let d = s.doc_mut()?;
            fixed_ids = apply_fixes(d, &tables, &selected);
            let after = collect_violations(d, &tables, &opts);
            split_ignored(after, &opts.ignore_ids).0
        }
    } else {
        active
    };

    let summary = build_summary(&remaining, fixed_ids.len(), ignored.len());
    let std_names: Vec<String> = loaded.into_iter().map(|l| l.path).collect();
    Ok(json!({
        "standards": std_names,
        "violations": remaining,
        "ignored": ignored,
        "fixed": fixed_ids,
        "summary": summary,
    }))
}

fn split_ignored(all: Vec<Violation>, ignore_ids: &HashSet<String>) -> (Vec<Violation>, Vec<String>) {
    if ignore_ids.is_empty() {
        return (all, Vec::new());
    }
    let mut active = Vec::with_capacity(all.len());
    let mut ignored = Vec::new();
    for v in all {
        if ignore_ids.contains(&v.id.to_ascii_lowercase()) {
            ignored.push(v.id);
        } else {
            active.push(v);
        }
    }
    (active, ignored)
}

fn build_summary(violations: &[Violation], fixed: usize, ignored: usize) -> AuditSummary {
    let mut s = AuditSummary { total: violations.len(), fixed, ignored, ..AuditSummary::default() };
    for v in violations {
        if v.fixable {
            s.fixable += 1;
        }
        if v.kind == ViolationKind::NonStandardName {
            s.non_standard += 1;
        }
        if v.kind == ViolationKind::EntityOverride {
            s.overrides += 1;
        }
    }
    s
}

fn collect_violations(d: &Drawing, tables: &StandardTables, opts: &CheckOptions) -> Vec<Violation> {
    let mut out = Vec::new();
    if opts.categories.contains(&Category::Layers) {
        audit_layers(d, tables, opts.check_non_standard, &mut out);
    }
    if opts.categories.contains(&Category::TextStyles) {
        audit_text_styles(d, tables, opts.check_non_standard, &mut out);
    }
    if opts.categories.contains(&Category::DimStyles) {
        audit_dim_styles(d, tables, opts.check_non_standard, &mut out);
    }
    if opts.categories.contains(&Category::Linetypes) {
        audit_linetypes(d, tables, opts.check_non_standard, &mut out);
    }
    if opts.check_by_layer {
        audit_bylayer_overrides(d, &mut out);
    }
    out
}

fn audit_layers(d: &Drawing, tables: &StandardTables, check_non_standard: bool, out: &mut Vec<Violation>) {
    for layer in &d.layers {
        if xref_layer(&layer.name) {
            continue;
        }
        if let Some(std_layer) = tables.layers.get(&layer.name.to_ascii_lowercase()) {
            let diffs = diff_layer(layer, std_layer);
            if !diffs.is_empty() {
                out.push(Violation {
                    id: format!("layer:mismatch:{}", layer.name),
                    kind: ViolationKind::PropertyMismatch,
                    category: "layers".into(),
                    name: layer.name.clone(),
                    fixable: true,
                    differences: diffs,
                    handles: Vec::new(),
                });
            }
        } else if check_non_standard && layer.name != "0" && !layer.name.eq_ignore_ascii_case("Defpoints") {
            let handles = handles_on_layer(d, &layer.name);
            out.push(Violation {
                id: format!("layer:nonstandard:{}", layer.name),
                kind: ViolationKind::NonStandardName,
                category: "layers".into(),
                name: layer.name.clone(),
                fixable: false,
                differences: Vec::new(),
                handles,
            });
        }
    }
}

pub(super) fn diff_layer(actual: &Layer, expected: &Layer) -> Vec<FieldDiff> {
    let mut diffs = Vec::new();
    if actual.color != expected.color {
        diffs.push(FieldDiff { field: "color".into(), actual: actual.color.name(), expected: expected.color.name() });
    }
    if !actual.linetype.eq_ignore_ascii_case(&expected.linetype) {
        diffs.push(FieldDiff { field: "linetype".into(), actual: actual.linetype.clone(), expected: expected.linetype.clone() });
    }
    if actual.lineweight != expected.lineweight {
        diffs.push(FieldDiff { field: "lineweight".into(), actual: actual.lineweight.name(), expected: expected.lineweight.name() });
    }
    if actual.plot != expected.plot {
        diffs.push(FieldDiff { field: "plot".into(), actual: actual.plot.to_string(), expected: expected.plot.to_string() });
    }
    if actual.transparency != expected.transparency {
        diffs.push(FieldDiff { field: "transparency".into(), actual: actual.transparency.to_string(), expected: expected.transparency.to_string() });
    }
    if !actual.plot_style.eq_ignore_ascii_case(&expected.plot_style) {
        diffs.push(FieldDiff { field: "plotStyle".into(), actual: actual.plot_style.clone(), expected: expected.plot_style.clone() });
    }
    diffs
}

fn audit_text_styles(d: &Drawing, tables: &StandardTables, check_non_standard: bool, out: &mut Vec<Violation>) {
    for ts in &d.text_styles {
        if xref_layer(&ts.name) {
            continue;
        }
        if let Some(std_ts) = tables.text_styles.get(&ts.name.to_ascii_lowercase()) {
            let diffs = diff_text_style(ts, std_ts);
            if !diffs.is_empty() {
                out.push(Violation {
                    id: format!("textStyle:mismatch:{}", ts.name),
                    kind: ViolationKind::PropertyMismatch,
                    category: "textStyles".into(),
                    name: ts.name.clone(),
                    fixable: true,
                    differences: diffs,
                    handles: Vec::new(),
                });
            }
        } else if check_non_standard && !ts.name.eq_ignore_ascii_case("Standard") {
            out.push(Violation {
                id: format!("textStyle:nonstandard:{}", ts.name),
                kind: ViolationKind::NonStandardName,
                category: "textStyles".into(),
                name: ts.name.clone(),
                fixable: false,
                differences: Vec::new(),
                handles: Vec::new(),
            });
        }
    }
}

pub(super) fn diff_text_style(actual: &TextStyle, expected: &TextStyle) -> Vec<FieldDiff> {
    let mut diffs = Vec::new();
    if !actual.font.eq_ignore_ascii_case(&expected.font) {
        diffs.push(FieldDiff { field: "font".into(), actual: actual.font.clone(), expected: expected.font.clone() });
    }
    if !actual.big_font.eq_ignore_ascii_case(&expected.big_font) {
        diffs.push(FieldDiff { field: "bigFont".into(), actual: actual.big_font.clone(), expected: expected.big_font.clone() });
    }
    if !approx_eq(actual.height, expected.height) {
        diffs.push(FieldDiff { field: "height".into(), actual: actual.height.to_string(), expected: expected.height.to_string() });
    }
    if !approx_eq(actual.width_factor, expected.width_factor) {
        diffs.push(FieldDiff { field: "widthFactor".into(), actual: actual.width_factor.to_string(), expected: expected.width_factor.to_string() });
    }
    if !approx_eq(actual.oblique, expected.oblique) {
        diffs.push(FieldDiff { field: "oblique".into(), actual: actual.oblique.to_string(), expected: expected.oblique.to_string() });
    }
    if actual.annotative != expected.annotative {
        diffs.push(FieldDiff { field: "annotative".into(), actual: actual.annotative.to_string(), expected: expected.annotative.to_string() });
    }
    diffs
}

fn audit_dim_styles(d: &Drawing, tables: &StandardTables, check_non_standard: bool, out: &mut Vec<Violation>) {
    for ds in &d.dim_styles {
        if xref_layer(&ds.name) {
            continue;
        }
        if let Some(std_ds) = tables.dim_styles.get(&ds.name.to_ascii_lowercase()) {
            let diffs = diff_dim_style(ds, std_ds);
            if !diffs.is_empty() {
                out.push(Violation {
                    id: format!("dimStyle:mismatch:{}", ds.name),
                    kind: ViolationKind::PropertyMismatch,
                    category: "dimStyles".into(),
                    name: ds.name.clone(),
                    fixable: true,
                    differences: diffs,
                    handles: Vec::new(),
                });
            }
        } else if check_non_standard && !ds.name.eq_ignore_ascii_case("Standard") {
            out.push(Violation {
                id: format!("dimStyle:nonstandard:{}", ds.name),
                kind: ViolationKind::NonStandardName,
                category: "dimStyles".into(),
                name: ds.name.clone(),
                fixable: false,
                differences: Vec::new(),
                handles: Vec::new(),
            });
        }
    }
}

pub(super) fn diff_dim_style(actual: &DimStyle, expected: &DimStyle) -> Vec<FieldDiff> {
    let mut diffs = Vec::new();
    if !approx_eq(actual.scale, expected.scale) {
        diffs.push(FieldDiff { field: "scale".into(), actual: actual.scale.to_string(), expected: expected.scale.to_string() });
    }
    if !approx_eq(actual.arrow_size, expected.arrow_size) {
        diffs.push(FieldDiff { field: "arrowSize".into(), actual: actual.arrow_size.to_string(), expected: expected.arrow_size.to_string() });
    }
    if !approx_eq(actual.text_height, expected.text_height) {
        diffs.push(FieldDiff { field: "textHeight".into(), actual: actual.text_height.to_string(), expected: expected.text_height.to_string() });
    }
    if !actual.text_style.eq_ignore_ascii_case(&expected.text_style) {
        diffs.push(FieldDiff { field: "textStyle".into(), actual: actual.text_style.clone(), expected: expected.text_style.clone() });
    }
    if actual.dim_line_color != expected.dim_line_color {
        diffs.push(FieldDiff { field: "dimLineColor".into(), actual: actual.dim_line_color.name(), expected: expected.dim_line_color.name() });
    }
    if actual.ext_line_color != expected.ext_line_color {
        diffs.push(FieldDiff { field: "extLineColor".into(), actual: actual.ext_line_color.name(), expected: expected.ext_line_color.name() });
    }
    if actual.text_color != expected.text_color {
        diffs.push(FieldDiff { field: "textColor".into(), actual: actual.text_color.name(), expected: expected.text_color.name() });
    }
    if actual.decimals != expected.decimals {
        diffs.push(FieldDiff { field: "decimals".into(), actual: actual.decimals.to_string(), expected: expected.decimals.to_string() });
    }
    if !approx_eq(actual.linear_factor, expected.linear_factor) {
        diffs.push(FieldDiff {
            field: "linearFactor".into(),
            actual: actual.linear_factor.to_string(),
            expected: expected.linear_factor.to_string(),
        });
    }
    if !actual.arrow_block.eq_ignore_ascii_case(&expected.arrow_block) {
        diffs.push(FieldDiff { field: "arrowBlock".into(), actual: actual.arrow_block.clone(), expected: expected.arrow_block.clone() });
    }
    if !approx_eq(actual.tick_size, expected.tick_size) {
        diffs.push(FieldDiff { field: "tickSize".into(), actual: actual.tick_size.to_string(), expected: expected.tick_size.to_string() });
    }
    if actual.annotative != expected.annotative {
        diffs.push(FieldDiff { field: "annotative".into(), actual: actual.annotative.to_string(), expected: expected.annotative.to_string() });
    }
    diffs
}

fn audit_linetypes(d: &Drawing, tables: &StandardTables, check_non_standard: bool, out: &mut Vec<Violation>) {
    for lt in &d.linetypes {
        if xref_layer(&lt.name) || builtin_linetype(&lt.name) {
            continue;
        }
        if let Some(std_lt) = tables.linetypes.get(&lt.name.to_ascii_lowercase()) {
            let diffs = diff_linetype(lt, std_lt);
            if !diffs.is_empty() {
                out.push(Violation {
                    id: format!("linetype:mismatch:{}", lt.name),
                    kind: ViolationKind::PropertyMismatch,
                    category: "linetypes".into(),
                    name: lt.name.clone(),
                    fixable: true,
                    differences: diffs,
                    handles: Vec::new(),
                });
            }
        } else if check_non_standard {
            out.push(Violation {
                id: format!("linetype:nonstandard:{}", lt.name),
                kind: ViolationKind::NonStandardName,
                category: "linetypes".into(),
                name: lt.name.clone(),
                fixable: false,
                differences: Vec::new(),
                handles: Vec::new(),
            });
        }
    }
}

pub(super) fn diff_linetype(actual: &Linetype, expected: &Linetype) -> Vec<FieldDiff> {
    let mut diffs = Vec::new();
    if actual.description != expected.description {
        diffs.push(FieldDiff { field: "description".into(), actual: actual.description.clone(), expected: expected.description.clone() });
    }
    if !patterns_match(&actual.pattern, &expected.pattern) {
        diffs.push(FieldDiff {
            field: "pattern".into(),
            actual: format!("{} dash(es)", actual.pattern.len()),
            expected: format!("{} dash(es)", expected.pattern.len()),
        });
    }
    diffs
}

fn patterns_match(a: &[cadcraft_doc::DashElement], b: &[cadcraft_doc::DashElement]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| {
            approx_eq(x.length, y.length)
                && x.text == y.text
                && x.shape == y.shape
                && x.style == y.style
                && approx_eq(x.scale, y.scale)
                && approx_eq(x.rotation, y.rotation)
                && approx_eq(x.offset.x, y.offset.x)
                && approx_eq(x.offset.y, y.offset.y)
                && x.absolute == y.absolute
        })
}

fn audit_bylayer_overrides(d: &Drawing, out: &mut Vec<Violation>) {
    let scan_store = |store: &EntityStore, out: &mut Vec<Violation>| {
        for e in store.iter() {
            let diffs = entity_override_diffs(e);
            if !diffs.is_empty() {
                let hex = e.handle.hex();
                out.push(Violation {
                    id: format!("override:{hex}"),
                    kind: ViolationKind::EntityOverride,
                    category: "entities".into(),
                    name: e.common.layer.clone(),
                    fixable: true,
                    differences: diffs,
                    handles: vec![hex],
                });
            }
        }
    };
    scan_store(&d.model, out);
    for layout in &d.layouts {
        scan_store(&layout.entities, out);
    }
    for block in d.blocks.values().filter(|b| b.xref_path.is_none()) {
        scan_store(&block.entities, out);
    }
}

fn entity_override_diffs(e: &Entity) -> Vec<FieldDiff> {
    let mut diffs = Vec::new();
    if e.common.color != Color::ByLayer {
        diffs.push(FieldDiff { field: "color".into(), actual: e.common.color.name(), expected: "ByLayer".into() });
    }
    if !e.common.linetype.eq_ignore_ascii_case("ByLayer") {
        diffs.push(FieldDiff { field: "linetype".into(), actual: e.common.linetype.clone(), expected: "ByLayer".into() });
    }
    if e.common.lineweight != Lineweight::ByLayer {
        diffs.push(FieldDiff { field: "lineweight".into(), actual: e.common.lineweight.name(), expected: "ByLayer".into() });
    }
    if e.common.transparency != Transparency::ByLayer {
        diffs.push(FieldDiff { field: "transparency".into(), actual: e.common.transparency.name(), expected: "ByLayer".into() });
    }
    if !e.common.plot_style.eq_ignore_ascii_case("ByLayer") {
        diffs.push(FieldDiff { field: "plotStyle".into(), actual: e.common.plot_style.clone(), expected: "ByLayer".into() });
    }
    diffs
}

fn apply_fixes(d: &mut Drawing, tables: &StandardTables, selected: &[Violation]) -> Vec<String> {
    let mut fixed = Vec::new();
    let mut override_ids = HashSet::new();

    for v in selected {
        match (v.kind, v.category.as_str()) {
            (ViolationKind::PropertyMismatch, "layers") if fix_layer(d, tables, &v.name) => fixed.push(v.id.clone()),
            (ViolationKind::PropertyMismatch, "textStyles") if fix_text_style(d, tables, &v.name) => fixed.push(v.id.clone()),
            (ViolationKind::PropertyMismatch, "dimStyles") if fix_dim_style(d, tables, &v.name) => fixed.push(v.id.clone()),
            (ViolationKind::PropertyMismatch, "linetypes") if fix_linetype(d, tables, &v.name) => fixed.push(v.id.clone()),
            (ViolationKind::EntityOverride, _) => {
                override_ids.insert(v.id.clone());
            }
            _ => {}
        }
    }

    if !override_ids.is_empty() {
        fixed.extend(reset_entity_overrides(d, &override_ids));
    }
    fixed
}

fn fix_layer(d: &mut Drawing, tables: &StandardTables, name: &str) -> bool {
    let Some(std_layer) = tables.layers.get(&name.to_ascii_lowercase()) else { return false };
    ensure_linetype(d, tables, &std_layer.linetype);
    let Some(layer) = d.layer_mut(name) else { return false };
    layer.color = std_layer.color;
    layer.linetype = std_layer.linetype.clone();
    layer.lineweight = std_layer.lineweight;
    layer.plot = std_layer.plot;
    layer.transparency = std_layer.transparency;
    layer.plot_style = std_layer.plot_style.clone();
    true
}

fn fix_text_style(d: &mut Drawing, tables: &StandardTables, name: &str) -> bool {
    let Some(std_ts) = tables.text_styles.get(&name.to_ascii_lowercase()) else { return false };
    let Some(ts) = d.text_styles.by_name_mut(name) else { return false };
    ts.font = std_ts.font.clone();
    ts.big_font = std_ts.big_font.clone();
    ts.height = std_ts.height;
    ts.width_factor = std_ts.width_factor;
    ts.oblique = std_ts.oblique;
    ts.annotative = std_ts.annotative;
    true
}

fn fix_dim_style(d: &mut Drawing, tables: &StandardTables, name: &str) -> bool {
    let Some(std_ds) = tables.dim_styles.get(&name.to_ascii_lowercase()) else { return false };
    ensure_text_style(d, tables, &std_ds.text_style);
    let Some(ds) = d.dim_styles.by_name_mut(name) else { return false };
    ds.scale = std_ds.scale;
    ds.arrow_size = std_ds.arrow_size;
    ds.text_height = std_ds.text_height;
    ds.text_style = std_ds.text_style.clone();
    ds.dim_line_color = std_ds.dim_line_color;
    ds.ext_line_color = std_ds.ext_line_color;
    ds.text_color = std_ds.text_color;
    ds.decimals = std_ds.decimals;
    ds.linear_factor = std_ds.linear_factor;
    ds.arrow_block = std_ds.arrow_block.clone();
    ds.tick_size = std_ds.tick_size;
    ds.annotative = std_ds.annotative;
    true
}

fn fix_linetype(d: &mut Drawing, tables: &StandardTables, name: &str) -> bool {
    let Some(std_lt) = tables.linetypes.get(&name.to_ascii_lowercase()) else { return false };
    let Some(lt) = d.linetypes.by_name_mut(name) else { return false };
    lt.description = std_lt.description.clone();
    lt.pattern = std_lt.pattern.clone();
    true
}

fn reset_entity_overrides(d: &mut Drawing, targets: &HashSet<String>) -> Vec<String> {
    let mut fixed = Vec::new();
    let mut clear_store = |store: &mut EntityStore| {
        let hs: Vec<_> = store.iter().filter(|e| targets.contains(&format!("override:{}", e.handle.hex()))).map(|e| e.handle).collect();
        for h in hs {
            if store.modify(h, set_common_bylayer) {
                fixed.push(format!("override:{}", h.hex()));
            }
        }
    };
    clear_store(&mut d.model);
    for layout in &mut d.layouts {
        clear_store(&mut layout.entities);
    }
    let block_names: Vec<String> = d.blocks.values().filter(|b| b.xref_path.is_none()).map(|b| b.name.clone()).collect();
    for key in block_names {
        if let Some(blk) = d.blocks.get_mut(&key) {
            clear_store(&mut Arc::make_mut(blk).entities);
        }
    }
    fixed
}

pub(super) fn set_common_bylayer(e: &mut Entity) {
    e.common.color = Color::ByLayer;
    e.common.linetype = "ByLayer".into();
    e.common.lineweight = Lineweight::ByLayer;
    e.common.transparency = Transparency::ByLayer;
    e.common.plot_style = "ByLayer".into();
}

pub(super) fn ensure_linetype(d: &mut Drawing, tables: &StandardTables, name: &str) {
    if builtin_linetype(name) || d.linetype(name).is_some() {
        return;
    }
    if let Some(std_lt) = tables.linetypes.get(&name.to_ascii_lowercase()) {
        d.linetypes.push(std_lt.clone());
    }
}

fn ensure_text_style(d: &mut Drawing, tables: &StandardTables, name: &str) {
    if d.text_style(name).is_some() {
        return;
    }
    if let Some(std_ts) = tables.text_styles.get(&name.to_ascii_lowercase()) {
        d.text_styles.push(std_ts.clone());
    }
}

fn handles_on_layer(d: &Drawing, name: &str) -> Vec<String> {
    let mut handles = Vec::new();
    let mut collect = |store: &EntityStore| {
        for e in store.iter() {
            if handles.len() >= MAX_OFFENDER_HANDLES {
                return;
            }
            if e.common.layer.eq_ignore_ascii_case(name) {
                handles.push(e.handle.hex());
            }
        }
    };
    collect(&d.model);
    for layout in &d.layouts {
        collect(&layout.entities);
    }
    for block in d.blocks.values().filter(|b| b.xref_path.is_none()) {
        collect(&block.entities);
    }
    handles
}

fn builtin_linetype(name: &str) -> bool {
    name.eq_ignore_ascii_case("Continuous") || name.eq_ignore_ascii_case("ByLayer") || name.eq_ignore_ascii_case("ByBlock")
}

fn approx_eq(a: f64, b: f64) -> bool {
    (a - b).abs() <= TOL
}
