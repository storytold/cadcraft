//! DATAEXTRACTION / EATTEXT: extract block attributes and entity geometry into CSV/TSV,
//! `.xlsx`, `.dxe` extraction templates, and live-linked `TABLE` schedules (`DATALINKUPDATE`).

mod query;
mod template;

use cadcraft_doc::{DataExtractionSpec, DataLink, EntityKind, ExtractionAggregate, ExtractionFilter, ExtractionSort, Handle, Table};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use self::query::{Cell, QueryResult, execute_query};
use crate::cmd::curves::KW;
use crate::cmd::table::make_table;
use crate::cmd::{CommandSpec, bad, bool_or, point_param, str_param, targets};
use crate::xlsx::{XlsxCell, format_a1_ref, write_xlsx};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

/// Table size limits (the TABLE command's).
const MAX_TABLE_ROWS: usize = 2000;
const MAX_TABLE_COLS: usize = 200;

const PARAMS: &str = "{blocks?: \"A*,B\", tags?: \"*\", types?: \"Line,Circle,LwPolyline,Hatch,Insert\", layers?: \"*\", nested?: bool, \
     properties?: [\"Layer\", \"Length\", \"Area\"], filters?: [{property, op: \"=\"|\"!=\"|\">\"|\"<\"|\"*\", value}], \
     groupBy?: [\"Layer\"], aggregates?: [{column, op: sum|avg|min|max|count, alias?}], sortBy?: [{column, desc?}], \
     totalsRow?: bool, combine?: bool, handles?, template?: \".dxe path\", saveTemplate?: \".dxe path\", \
     file?: path (.csv|.txt|.tsv|.xlsx), sheet?, at?: [x,y], title?, link?: bool} → {columns, rows, file?, template?, table?}";

pub(in crate::cmd::blocks) fn dataextraction_spec() -> CommandSpec {
    CommandSpec::new("dataextraction", "Data Extraction...", run)
        .menu(&["Tools", "Data Extraction..."])
        .alias(&["dx"])
        .params(PARAMS)
        .interactive(|_| Ok(Box::new(ExtractM::default())))
}

/// ATTOUT: block references' attribute values to a tab-separated file, one row per reference, for
/// editing elsewhere and reading back with ATTIN.
pub(in crate::cmd::blocks) fn attout_spec() -> CommandSpec {
    CommandSpec::new("attout", "Export Attribute Values...", run_attout)
        .params("{file: path (always tab-separated), blocks?: \"A*,B\" (block names, wildcards, default *), tags?: attribute tags to include (wildcards, default *), handles? (default: the block references in model space and every layout)} → {columns, rows, file}")
        .interactive(|_| Ok(Box::new(ExtractM { attout: true, ..ExtractM::default() })))
}

/// EATTEXT: the older name of the same command.
pub(in crate::cmd::blocks) fn eattext_spec() -> CommandSpec {
    CommandSpec::new("eattext", "Data Extraction...", run).params(PARAMS).interactive(|_| Ok(Box::new(ExtractM::default())))
}

/// `text` as a CSV field: neutralizes non-numeric literal formula prefixes when `neutralize` is true.
fn csv_field(text: &str, sep: char, neutralize: bool) -> String {
    if neutralize {
        crate::cmd::table::csv_safe_field(text, sep, false)
    } else if text.contains(sep) || text.contains('"') || text.contains('\n') || text.contains('\r') {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

/// The rows as CSV (or tab-separated with `sep` '\t'), header first.
fn format_csv(columns: &[String], rows: &[Vec<Cell>], sep: char, neutralize: bool) -> String {
    let line = |cells: Vec<String>| cells.iter().map(|c| csv_field(c, sep, neutralize)).collect::<Vec<_>>().join(&sep.to_string());
    let mut out = line(columns.to_vec());
    out.push_str("\r\n");
    for r in rows {
        out.push_str(&line(r.iter().map(Cell::text).collect()));
        out.push_str("\r\n");
    }
    out
}

/// Write extracted bytes to `path` atomically, held to automation roots (`atomic_write` requires an
/// existing parent directory, preserving standard missing-folder error reporting).
fn write_output_bytes(path: &str, bytes: &[u8]) -> Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let p = std::path::Path::new(path);
        crate::file_access::check_write(p).map_err(|e| bad("dataextraction", e))?;
        crate::atomic_write::write_atomic(p, bytes).map_err(|e| EngineError::Other(format!("{path}: {e}")))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = bytes;
        Err(EngineError::Other(format!("{path}: files can't be written in the browser")))
    }
}

/// Build an extraction `Table` entity (header + data rows + optional `=Sum(...)` totals formulas).
fn build_table(s: &Session, at: Vec2, title: Option<&str>, res: &QueryResult) -> Table {
    let st = {
        let d = match s.doc() {
            Ok(d) => d,
            Err(_) => return make_table(&Default::default(), at, 1, 1, None, None, title, None, &[]),
        };
        let cur = d.header.str("CTABLESTYLE", "Standard");
        d.table_styles.iter().find(|t| t.name.eq_ignore_ascii_case(&cur)).or(d.table_styles.first()).cloned().unwrap_or_default()
    };
    let text_rows: Vec<Vec<String>> = res.rows.iter().map(|r| r.iter().map(Cell::text).collect()).collect();
    let mut t = make_table(&st, at, res.rows.len(), res.columns.len().max(1), None, None, title, Some(res.columns.clone()), &text_rows);
    apply_totals_formulas(&mut t, res);
    resize_table_columns(&mut t, &st, &res.columns, &text_rows);
    if !t.cells.is_empty() {
        crate::cmd::table::formula::recalc(&mut t, &st);
    }
    t
}

/// Attach `=Sum(...)` formulas onto numeric columns of the totals row when `res.has_totals_row`
/// and displayed 4-decimal cell text preserves exact summation without rounding drift.
fn apply_totals_formulas(t: &mut Table, res: &QueryResult) {
    if !res.has_totals_row || res.rows.len() < 2 {
        return;
    }
    let data_rows = res.rows.len() - 1;
    let first_data = usize::from(t.title) + usize::from(t.header);
    let last_data = first_data + data_rows - 1;
    let total_row_idx = first_data + data_rows;
    let Some(total_row) = t.cells.get_mut(total_row_idx) else { return };
    for (col, cell) in total_row.iter_mut().enumerate() {
        let is_num = res.numeric_cols.get(col).copied().unwrap_or(false)
            && res.rows[..data_rows].iter().all(|r| r.get(col).is_some_and(|v| v.as_f64().is_some() || v.text().is_empty()))
            && res.rows[..data_rows].iter().any(|r| r.get(col).and_then(Cell::as_f64).is_some());
        if is_num {
            let exact_sum: f64 = res.rows[..data_rows].iter().filter_map(|r| r.get(col).and_then(Cell::as_f64)).sum();
            let displayed_sum: f64 =
                res.rows[..data_rows].iter().filter_map(|r| r.get(col).and_then(|c| c.text().parse::<f64>().ok().filter(|v| v.is_finite()))).sum();
            if (exact_sum - displayed_sum).abs() <= 1e-9 {
                let start_ref = format_a1_ref(first_data, col);
                let end_ref = format_a1_ref(last_data, col);
                cell.formula = Some(format!("=Sum({start_ref}:{end_ref})"));
            }
        }
    }
}

/// Auto-fit column widths to cell text lengths using `st` typography metrics.
fn resize_table_columns(t: &mut Table, st: &cadcraft_doc::TableStyle, columns: &[String], text_rows: &[Vec<String>]) {
    for (c, w) in t.col_widths.iter_mut().enumerate() {
        let chars = std::iter::once(columns.get(c).map_or(0, |h| h.chars().count()))
            .chain(text_rows.iter().map(|r| r.get(c).map_or(0, |v| v.chars().count())))
            .max()
            .unwrap_or(0)
            .clamp(1, 80);
        *w = chars as f64 * st.text_height * 0.9 + 2.0 * st.margin + st.text_height;
    }
}

/// Insert a `TABLE` entity (and attach `DataLink` if `live_link` is true).
fn insert_table(s: &mut Session, at: Vec2, title: Option<&str>, res: &QueryResult, spec: &DataExtractionSpec, live_link: bool) -> Result<String> {
    let mut t = build_table(s, at, title, res);
    if live_link {
        t.data_link =
            Some(DataLink { path: String::new(), start_row: usize::from(title.is_some()), sheet: None, range: None, extraction: Some(spec.clone()) });
    }
    Ok(s.add_entity(EntityKind::Table(t))?.hex())
}

/// Refresh a live `DATAEXTRACTION` `Table` in-place via `DATALINKUPDATE`.
pub(crate) fn refresh_extraction_table(s: &mut Session, h: Handle, link: &DataLink) -> Result<(usize, usize)> {
    let id = "datalinkupdate";
    let Some(spec) = link.extraction.as_ref() else {
        return Err(bad(id, "table has no live extraction specification"));
    };
    let (res, st, title) = {
        let d = s.doc()?;
        let t = match d.entity(h).map(|e| &e.kind) {
            Some(EntityKind::Table(t)) => t,
            _ => return Err(bad(id, "object is not a table")),
        };
        let res = execute_query(d, None, Some(h), spec)?;
        let st = d.table_styles.iter().find(|ts| ts.name.eq_ignore_ascii_case(&t.style)).or(d.table_styles.first()).cloned().unwrap_or_default();
        (res, st, t.title)
    };
    if res.rows.len().saturating_add(2) > MAX_TABLE_ROWS || res.columns.len() > MAX_TABLE_COLS {
        return Err(bad(id, format!("Too much data for a table ({} rows, {} columns).", res.rows.len(), res.columns.len())));
    }
    let mut payload = Vec::with_capacity(res.rows.len() + 1);
    payload.push(res.columns.clone());
    payload.extend(res.rows.iter().map(|r| r.iter().map(Cell::text).collect::<Vec<_>>()));

    let mut size = (0, 0);
    s.doc_mut()?
        .modify_entity(h, |e| {
            if let EntityKind::Table(t) = &mut e.kind {
                t.header = true;
                let start = usize::from(title);
                if let Some(dl) = &mut t.data_link {
                    dl.start_row = start;
                }
                crate::cmd::table::breaks::fill(t, start, &payload);
                apply_totals_formulas(t, &res);
                let text_rows = &payload[1..];
                resize_table_columns(t, &st, &res.columns, text_rows);
                crate::cmd::table::formula::recalc(t, &st);
                size = (t.cells.len(), t.col_widths.len());
            }
        })
        .map_err(|e| bad(id, e.to_string()))?;
    Ok(size)
}

fn parse_string_list(p: &Value, key: &str, max_items: usize) -> Result<Option<Vec<String>>> {
    let Some(val) = p.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    match val {
        Value::Array(arr) => {
            if arr.len() > max_items {
                return Err(bad("dataextraction", format!("`{key}` exceeds {max_items} items")));
            }
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item.as_str().ok_or_else(|| bad("dataextraction", format!("`{key}` entries must be strings")))?;
                if !s.trim().is_empty() {
                    out.push(s.trim().to_string());
                }
            }
            Ok(Some(out))
        }
        Value::String(s) => {
            let out: Vec<String> = s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(str::to_string).collect();
            if out.len() > max_items {
                return Err(bad("dataextraction", format!("`{key}` exceeds {max_items} items")));
            }
            Ok(Some(out))
        }
        _ => Err(bad("dataextraction", format!("`{key}` must be an array of strings"))),
    }
}

fn parse_filters_param(p: &Value) -> Result<Option<Vec<ExtractionFilter>>> {
    let Some(val) = p.get("filters").filter(|v| !v.is_null()) else { return Ok(None) };
    let arr = val.as_array().ok_or_else(|| bad("dataextraction", "`filters` must be an array of {property, op, value}"))?;
    if arr.len() > 200 {
        return Err(bad("dataextraction", "`filters` exceeds 200 entries"));
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let property = item
            .get("property")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| bad("dataextraction", "filter missing `property`"))?;
        let op = item
            .get("op")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| bad("dataextraction", "filter missing `op`"))?;
        let val_str = match item.get("value") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Bool(b)) => b.to_string(),
            _ => return Err(bad("dataextraction", "filter `value` must be a string, number, or bool")),
        };
        out.push(ExtractionFilter { property: property.to_string(), op: op.to_string(), value: val_str });
    }
    Ok(Some(out))
}

fn parse_aggregates_param(p: &Value) -> Result<Option<Vec<ExtractionAggregate>>> {
    let Some(val) = p.get("aggregates").filter(|v| !v.is_null()) else { return Ok(None) };
    let arr = val.as_array().ok_or_else(|| bad("dataextraction", "`aggregates` must be an array of {column, op, alias?}"))?;
    if arr.len() > 200 {
        return Err(bad("dataextraction", "`aggregates` exceeds 200 entries"));
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let op = item
            .get("op")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| bad("dataextraction", "aggregate missing `op`"))?;
        let column = match item.get("column") {
            None | Some(Value::Null) => "*".to_string(),
            Some(Value::String(s)) => s.trim().to_string(),
            Some(_) => return Err(bad("dataextraction", "aggregate `column` must be a string")),
        };
        let alias = item.get("alias").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        out.push(ExtractionAggregate { column, op: op.to_string(), alias });
    }
    Ok(Some(out))
}

fn parse_sort_param(p: &Value) -> Result<Option<Vec<ExtractionSort>>> {
    let Some(val) = p.get("sortBy").filter(|v| !v.is_null()) else { return Ok(None) };
    let arr = val.as_array().ok_or_else(|| bad("dataextraction", "`sortBy` must be an array"))?;
    if arr.len() > 200 {
        return Err(bad("dataextraction", "`sortBy` exceeds 200 entries"));
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        match item {
            Value::String(col) if !col.trim().is_empty() => out.push(ExtractionSort { column: col.trim().to_string(), desc: false }),
            Value::Object(obj) => {
                let col = obj
                    .get("column")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| bad("dataextraction", "sortBy object missing `column`"))?;
                let desc = obj.get("desc").and_then(Value::as_bool).unwrap_or(false);
                out.push(ExtractionSort { column: col.to_string(), desc });
            }
            _ => return Err(bad("dataextraction", "`sortBy` items must be strings or {column, desc?}")),
        }
    }
    Ok(Some(out))
}

fn capped_selector(p: &Value, key: &str) -> Result<Option<String>> {
    let Some(v) = str_param(p, key).map(str::trim).filter(|s| !s.is_empty()) else { return Ok(None) };
    if v.chars().count() > 512 {
        return Err(bad("dataextraction", format!("`{key}` exceeds 512 characters")));
    }
    Ok(Some(v.to_string()))
}

/// Build an effective [`DataExtractionSpec`] by loading an optional `.dxe` template and merging
/// explicit JSON overrides.
fn build_spec(p: &Value) -> Result<DataExtractionSpec> {
    let mut spec = match str_param(p, "template").map(str::trim).filter(|s| !s.is_empty()) {
        Some(path) => template::load_template(path)?,
        None => DataExtractionSpec::default(),
    };
    if let Some(v) = capped_selector(p, "blocks")? {
        spec.blocks = Some(v);
    }
    if let Some(v) = capped_selector(p, "tags")? {
        spec.tags = Some(v);
    }
    if let Some(v) = capped_selector(p, "types")? {
        spec.types = Some(v);
    }
    if let Some(v) = capped_selector(p, "layers")? {
        spec.layers = Some(v);
    }
    if let Some(v) = p.get("nested").and_then(Value::as_bool) {
        spec.nested = v;
    }
    if let Some(v) = p.get("combine").and_then(Value::as_bool) {
        spec.combine = Some(v);
    }
    if let Some(v) = parse_string_list(p, "properties", 200)? {
        spec.properties = v;
    }
    if let Some(v) = parse_filters_param(p)? {
        spec.filters = v;
    }
    if let Some(v) = parse_string_list(p, "groupBy", 200)? {
        spec.group_by = v;
    }
    if let Some(v) = parse_aggregates_param(p)? {
        spec.aggregates = v;
    }
    if let Some(v) = parse_sort_param(p)? {
        spec.sort_by = v;
    }
    if let Some(v) = p.get("totalsRow").and_then(Value::as_bool) {
        spec.totals_row = v;
    }
    if let Some(v) = capped_selector(p, "title")? {
        spec.title = Some(v);
    }
    spec.sanitize().ok_or_else(|| bad("dataextraction", "extraction specification exceeds field or item limits"))
}

#[derive(Default)]
struct OutputOpts<'a> {
    file: Option<&'a str>,
    sheet: Option<&'a str>,
    at: Option<Vec2>,
    save_tpl: Option<&'a str>,
    live_link: bool,
    /// Write the CSV/TSV file tab-separated whatever its extension (ATTOUT).
    tab: bool,
}

fn normalize_dest_path(raw: &str) -> std::path::PathBuf {
    let p = std::path::Path::new(raw);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(p)
    } else {
        p.to_path_buf()
    };
    let abs = match (abs.parent().and_then(|d| std::fs::canonicalize(d).ok()), abs.file_name()) {
        (Some(dir), Some(name)) => dir.join(name),
        _ => abs,
    };
    let mut norm = std::path::PathBuf::new();
    for comp in abs.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !matches!(norm.components().next_back(), Some(std::path::Component::RootDir | std::path::Component::Prefix(_)) | None) {
                    norm.pop();
                }
            }
            c => norm.push(c),
        }
    }
    norm
}

fn same_dest_path(a: &str, b: &str) -> bool {
    let pa = normalize_dest_path(a);
    let pb = normalize_dest_path(b);
    if cfg!(windows) { pa.to_string_lossy().eq_ignore_ascii_case(&pb.to_string_lossy()) } else { pa == pb }
}

/// Run extraction, write any requested `.dxe`/CSV/`.xlsx` files, and insert a `TABLE` at `at`.
fn extract(s: &mut Session, p: &Value, spec: &DataExtractionSpec, out: OutputOpts<'_>) -> Result<Value> {
    if out.live_link && out.at.is_none() {
        return Err(bad("dataextraction", "`link: true` requires `at` to insert a table"));
    }
    if let (Some(tpl_path), Some(file_path)) = (out.save_tpl, out.file)
        && same_dest_path(tpl_path, file_path)
    {
        return Err(bad("dataextraction", "`saveTemplate` and `file` cannot target the same destination"));
    }
    let handles = if p.get("handles").is_some() || p.get("handle").is_some() { Some(targets(s, p)?) } else { None };
    if out.live_link && handles.is_some() {
        return Err(bad("dataextraction", "`link: true` is only supported for full-drawing extractions, not explicit `handles` selections"));
    }
    let res = execute_query(s.doc()?, handles.as_deref(), None, spec)?;

    if out.at.is_some() && (res.rows.len().saturating_add(2) > MAX_TABLE_ROWS || res.columns.len() > MAX_TABLE_COLS) {
        return Err(EngineError::Other(format!("Too much data for a table ({} rows, {} columns).", res.rows.len(), res.columns.len())));
    }

    let mut r = json!({
        "columns": res.columns,
        "rows": res.rows.iter().map(|row| row.iter().map(Cell::json).collect::<Vec<_>>()).collect::<Vec<_>>(),
    });
    if let Some(tpl_path) = out.save_tpl {
        template::save_template(tpl_path, spec)?;
        r["template"] = json!(tpl_path);
    }
    if let Some(path) = out.file {
        if !out.tab && std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsx")) {
            let mut xlsx_rows = Vec::with_capacity(res.rows.len() + 1);
            xlsx_rows.push(res.columns.iter().map(|c| XlsxCell::Text(c.clone())).collect());
            xlsx_rows.extend(res.rows.iter().map(|row| row.iter().map(Cell::to_xlsx).collect()));
            let bytes = write_xlsx(out.sheet.unwrap_or("Extraction"), &xlsx_rows, true).map_err(|e| bad("dataextraction", format!("{path}: {e}")))?;
            write_output_bytes(path, &bytes)?;
        } else {
            let tab =
                out.tab || std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("txt") || e.eq_ignore_ascii_case("tsv"));
            let csv = format_csv(&res.columns, &res.rows, if tab { '\t' } else { ',' }, !out.tab);
            write_output_bytes(path, csv.as_bytes())?;
        }
        r["file"] = json!(path);
    }
    if let Some(at) = out.at {
        r["table"] = json!(insert_table(s, at, spec.title.as_deref(), &res, spec, out.live_link)?);
    }
    Ok(r)
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let spec = build_spec(p)?;
    let at = match p.get("at") {
        None | Some(Value::Null) => None,
        Some(_) => Some(point_param(p, "at").ok_or_else(|| bad("dataextraction", "`at` must be a point [x, y]"))?),
    };
    let out = OutputOpts {
        file: str_param(p, "file").filter(|f| !f.trim().is_empty()),
        sheet: str_param(p, "sheet").filter(|s| !s.trim().is_empty()),
        at,
        save_tpl: str_param(p, "saveTemplate").filter(|f| !f.trim().is_empty()),
        live_link: bool_or(p, "link", false),
        tab: false,
    };
    extract(s, p, &spec, out)
}

/// ATTOUT: DATAEXTRACTION with one row per reference, written tab-separated: the file ATTIN reads.
fn run_attout(s: &mut Session, p: &Value) -> Result<Value> {
    let spec = DataExtractionSpec {
        blocks: capped_selector(p, "blocks")?,
        tags: capped_selector(p, "tags")?,
        combine: Some(false),
        ..DataExtractionSpec::default()
    };
    let file = str_param(p, "file").filter(|f| !f.trim().is_empty()).ok_or_else(|| bad("attout", "`file` is required"))?;
    extract(s, p, &spec, OutputOpts { file: Some(file), tab: true, ..OutputOpts::default() })
}

// ---------------- command line ----------------

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Blocks,
    Combine,
    Output,
    Point,
    File,
}

/// DATAEXTRACTION at the command line: blocks, combine, then a table and/or a file.
#[derive(Default)]
struct ExtractM {
    stage: Stage,
    blocks: Option<String>,
    combine: bool,
    table: bool,
    file: bool,
    at: Option<Vec2>,
    /// ATTOUT: one row per reference, straight to a tab-separated file.
    attout: bool,
}

impl ExtractM {
    fn spec(&self) -> DataExtractionSpec {
        DataExtractionSpec { blocks: self.blocks.clone(), combine: Some(self.combine && !self.attout), ..DataExtractionSpec::default() }
    }

    /// The default file name: the drawing's, with a .csv extension (.txt for ATTOUT).
    fn default_file(&self, s: &Session) -> String {
        let ext = if self.attout { "txt" } else { "csv" };
        let Ok(st) = s.state() else { return format!("extraction.{ext}") };
        let base = st.path.clone().unwrap_or_else(|| st.title.clone());
        std::path::Path::new(&base).with_extension(ext).to_string_lossy().into_owned()
    }

    fn finish(&mut self, s: &mut Session, file: Option<&str>) -> Result<Step> {
        let out = OutputOpts { file, at: self.at, tab: self.attout, ..OutputOpts::default() };
        let r = extract(s, &json!({}), &self.spec(), out)?;
        let n = r["rows"].as_array().map_or(0, Vec::len);
        s.echo(format!("{n} row{} extracted.", if n == 1 { "" } else { "s" }));
        if let Some(f) = r["file"].as_str() {
            s.echo(format!("Written to {f}."));
        }
        Ok(Step::Done)
    }

    fn after_point(&mut self, s: &mut Session) -> Result<Step> {
        if self.file {
            self.stage = Stage::File;
            Ok(Step::Continue)
        } else {
            self.finish(s, None)
        }
    }
}

impl Interactive for ExtractM {
    fn name(&self) -> &'static str {
        if self.attout { "ATTOUT" } else { "DATAEXTRACTION" }
    }
    fn prompt(&self, s: &Session) -> Prompt {
        match self.stage {
            Stage::Blocks => Prompt::new("Enter block names to extract", Accept::TEXT).default("*"),
            Stage::Combine => Prompt::new("Combine identical rows?", KW).kw(&["Yes", "No"]).default("Yes"),
            Stage::Output => Prompt::new("Where should the data go?", KW).kw(&["Table", "File", "Both"]).default("Table"),
            Stage::Point => Prompt::new("Specify insertion point of the table", Accept::POINT),
            Stage::File => Prompt::new("Enter file name", Accept::TEXT).default(self.default_file(s)),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match self.stage {
            Stage::Blocks => {
                let spec = match &i {
                    Input::Text(t) if !t.trim().is_empty() => t.trim().to_string(),
                    Input::Text(_) | Input::Enter => "*".into(),
                    _ => return Ok(Step::Continue),
                };
                self.blocks = Some(spec);
                self.stage = if self.attout { Stage::File } else { Stage::Combine };
            }
            Stage::Combine => {
                self.combine = match &i {
                    Input::Keyword(k) if k == "No" => false,
                    Input::Keyword(_) | Input::Enter => true,
                    _ => return Err(EngineError::Other("Invalid option keyword.".into())),
                };
                self.stage = Stage::Output;
            }
            Stage::Output => {
                (self.table, self.file) = match &i {
                    Input::Keyword(k) if k == "File" => (false, true),
                    Input::Keyword(k) if k == "Both" => (true, true),
                    Input::Keyword(_) | Input::Enter => (true, false),
                    _ => return Err(EngineError::Other("Invalid option keyword.".into())),
                };
                self.stage = if self.table { Stage::Point } else { Stage::File };
            }
            Stage::Point => match i {
                Input::Point(p) => {
                    self.at = Some(p);
                    return self.after_point(s);
                }
                Input::Enter => return Ok(Step::Cancel),
                _ => {}
            },
            Stage::File => {
                let f = match &i {
                    Input::Text(t) if !t.trim().is_empty() => t.trim().to_string(),
                    Input::Text(_) | Input::Enter => self.default_file(s),
                    _ => return Ok(Step::Continue),
                };
                return self.finish(s, Some(&f));
            }
        }
        Ok(Step::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_quotes_separators_quotes_and_line_breaks() {
        assert_eq!(csv_field("plain", ',', true), "plain");
        assert_eq!(csv_field("a,b", ',', true), "\"a,b\"");
        assert_eq!(csv_field("say \"hi\"", ',', true), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_field("a,b", '\t', true), "a,b");
        assert_eq!(csv_field("=1+1", ',', true), "'=1+1");
        assert_eq!(csv_field("-1+1", ',', true), "'-1+1");
        assert_eq!(csv_field("-5.5", ',', true), "-5.5");
        assert_eq!(csv_field("\tcmd", ',', true), "'\tcmd");
        assert_eq!(csv_field("\tcmd", '\t', true), "\"'\tcmd\"");
        assert_eq!(csv_field("=A1", '\t', false), "=A1");
        assert_eq!(Cell::Num(-0.00001).text(), "0");
        assert_eq!(Cell::Num(2.5).text(), "2.5");
    }
}
