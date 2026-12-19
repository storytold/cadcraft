//! Table breaking (`table.break`) and data links (DATALINK, DATALINKUPDATE: cells filled from a
//! CSV file).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

use cadcraft_doc::{BreakDirection, DataLink, EntityKind, Handle, Table, TableBreak, TableCell};
use serde_json::{Value, json};

use super::cells::cell_of;
use super::{MAX_COLS, MAX_ROWS, anchors, edit, set_anchors, table_handle, usize_param};
use crate::cmd::machines::SelectRun;
use crate::cmd::{CommandSpec, bad, bool_or, str_param};
use crate::{Accept, DocState, Input, Interactive, Prompt, Result, Session, Step};

/// Largest linked file read (bytes).
#[cfg(not(target_arch = "wasm32"))]
const MAX_LINK_BYTES: usize = 8 << 20;
/// Most files remembered per drawing as linked by the user ([`DocState::chosen_links`]).
const MAX_CHOSEN_LINKS: usize = 1000;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("table.break", "Table Breaks", run_break)
            .params(
                "{handle, enabled?, direction?: right|left|down, repeatTop?, repeatBottom?, height? (largest part height), heights?: [first parts], \
                 spacing?, resetPositions?: bool} → {parts}",
            )
            .interactive(|_| Ok(Box::new(BreakM::default()))),
        CommandSpec::new("datalink", "Data Link...", run_datalink)
            .menu(&["Insert", "Data Link..."])
            .params("{handle, path (.csv, .txt/.tsv tab-separated, .xlsx, .xlsm), sheet? (name or 1-based index), range? (e.g. A2:D10), startRow? (default: below the title), remove?: bool} → {handle, rows, cols}"),
        CommandSpec::new("datalinkupdate", "Update Data Links", run_update)
            .params(
                "{handles?, direction?: read|write (default: read)} (default: every linked table) → {updated, direction, errors, message}; \
                 supports CSV/TSV, .xlsx/.xlsm, and live DATAEXTRACTION tables; a saved file link is read/written only inside the drawing's \
                 folder, unless DATALINK linked that file since the drawing was opened",
            )
            .interactive(|_| Ok(Box::new(SelectRun::new("datalinkupdate", "DATALINKUPDATE")))),
    ]
}

// ---------------------------------------------------------------- table breaking

fn run_break(s: &mut Session, p: &Value) -> Result<Value> {
    let id = "table.break";
    let num = |k: &str| -> Result<Option<f64>> {
        match p.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.as_f64().filter(|x| x.is_finite() && *x >= 0.0 && *x <= 1e12).map(Some).ok_or_else(|| bad(id, format!("invalid {k}: {v}"))),
        }
    };
    let height = num("height")?;
    let spacing = num("spacing")?;
    let heights: Option<Vec<f64>> = match p.get("heights") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => Some(
            a.iter()
                .take(cadcraft_doc::MAX_TABLE_PARTS)
                .map(|v| v.as_f64().filter(|x| x.is_finite() && *x >= 0.0 && *x <= 1e12))
                .collect::<Option<Vec<f64>>>()
                .ok_or_else(|| bad(id, "`heights` must be non-negative numbers"))?,
        ),
        Some(v) => return Err(bad(id, format!("invalid heights: {v}"))),
    };
    let direction = match str_param(p, "direction").map(|d| d.trim().to_ascii_lowercase()) {
        None => None,
        Some(d) => Some(match d.as_str() {
            "right" | "r" => BreakDirection::Right,
            "left" | "l" => BreakDirection::Left,
            "down" | "d" => BreakDirection::Down,
            _ => return Err(bad(id, format!("invalid direction {d} (right, left, down)"))),
        }),
    };
    let r = edit(s, p, id, |t| {
        let mut b = t.breaks.clone().unwrap_or_default();
        // Giving a height switches breaking on unless `enabled` says otherwise.
        b.enabled = p.get("enabled").and_then(Value::as_bool).unwrap_or(b.enabled || height.is_some_and(|h| h > 0.0));
        if let Some(d) = direction {
            b.direction = d;
        }
        if let Some(v) = p.get("repeatTop").and_then(Value::as_bool) {
            b.repeat_top = v;
        }
        if let Some(v) = p.get("repeatBottom").and_then(Value::as_bool) {
            b.repeat_bottom = v;
        }
        if let Some(h) = height {
            b.height = h;
        }
        if let Some(h) = heights {
            b.heights = h;
        }
        if let Some(sp) = spacing {
            b.spacing = sp;
        }
        if bool_or(p, "resetPositions", false) {
            b.offsets.clear();
        }
        t.breaks = if b == TableBreak::default() { None } else { Some(b) };
        Ok(())
    })?;
    let h = r.get("handle").and_then(Value::as_str).and_then(Handle::parse_hex);
    let parts = match h.and_then(|h| s.doc().ok()?.entity(h)).map(|e| &e.kind) {
        Some(EntityKind::Table(t)) => t.parts().len(),
        _ => 1,
    };
    Ok(json!({ "handle": r["handle"], "parts": parts }))
}

/// `table.break` at the command line: select a table, then the part height (or Off).
#[derive(Default)]
struct BreakM {
    table: Option<Handle>,
}

impl Interactive for BreakM {
    fn name(&self) -> &'static str {
        "TABLEBREAK"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.table {
            None => Prompt::new("Select a table", Accept::SELECT),
            Some(_) => Prompt::new("Enter maximum part height", Accept::POINT_OR_NUMBER).kw(&["Off"]),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let table_at = |s: &Session, p| {
            let d = s.doc().ok()?;
            d.space(&s.space())?.iter().find(|e| matches!(&e.kind, EntityKind::Table(t) if cell_of(t, p).is_some())).map(|e| e.handle)
        };
        match (self.table, i) {
            (_, Input::Cancel) => Ok(Step::Cancel),
            (None, Input::Pick(hs)) => {
                let d = s.doc()?;
                self.table = hs.into_iter().find(|h| d.entity(*h).is_some_and(|e| matches!(e.kind, EntityKind::Table(_))));
                if self.table.is_none() {
                    s.echo("The object is not a table.");
                }
                Ok(Step::Continue)
            }
            (None, Input::Point(p)) => {
                self.table = table_at(s, p);
                if self.table.is_none() {
                    s.echo("No table there.");
                }
                Ok(Step::Continue)
            }
            (None, Input::Enter) => Ok(Step::Cancel),
            (None, _) => Ok(Step::Continue),
            (Some(_), Input::Enter) => Ok(Step::Done),
            (Some(h), Input::Text(t) | Input::Keyword(t)) => {
                let params = if t.trim().eq_ignore_ascii_case("off") || t.trim().eq_ignore_ascii_case("o") {
                    json!({ "handle": h.hex(), "enabled": false })
                } else {
                    match super::super::machines::number(&t).filter(|v| v.is_finite() && *v > 0.0) {
                        Some(v) => json!({ "handle": h.hex(), "height": v, "enabled": true }),
                        None => {
                            s.echo("Requires a positive number or Off.");
                            return Ok(Step::Continue);
                        }
                    }
                };
                let r = run_break(s, &params)?;
                s.echo(format!("Table in {} part(s).", r["parts"]));
                Ok(Step::Done)
            }
            (Some(_), _) => Ok(Step::Continue),
        }
    }
}

// ---------------------------------------------------------------- data links

/// Parse CSV text with explicit bounds and report whether rows/columns were truncated.
pub(crate) fn parse_csv_checked_bounded(text: &str, sep: char, max_rows: usize, max_cols: usize) -> (Vec<Vec<String>>, bool) {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut in_record = false;
    let mut truncated = false;
    let mut chars = text.chars().peekable();
    let push_field = |row: &mut Vec<String>, field: &mut String, truncated: &mut bool| {
        if row.len() < max_cols {
            row.push(std::mem::take(field));
        } else {
            field.clear();
            *truncated = true;
        }
    };
    while let Some(c) = chars.next() {
        if rows.len() >= max_rows {
            truncated = true;
            break;
        }
        if quoted {
            in_record = true;
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && field.is_empty() {
            in_record = true;
            quoted = true;
        } else if c == sep {
            in_record = true;
            push_field(&mut row, &mut field, &mut truncated);
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            push_field(&mut row, &mut field, &mut truncated);
            rows.push(std::mem::take(&mut row));
            in_record = false;
        } else {
            in_record = true;
            field.push(c);
        }
    }
    if in_record {
        if rows.len() < max_rows {
            push_field(&mut row, &mut field, &mut truncated);
            rows.push(row);
        } else {
            truncated = true;
        }
    }
    (rows, truncated)
}

/// Parse CSV text and report whether rows/columns were truncated at `MAX_ROWS` / `MAX_COLS`.
#[cfg(test)]
pub(crate) fn parse_csv_checked(text: &str, sep: char) -> (Vec<Vec<String>>, bool) {
    parse_csv_checked_bounded(text, sep, MAX_ROWS, MAX_COLS)
}

/// Parse CSV text (quotes with doubled quotes inside, CRLF or LF), bounded to the table limits.
#[cfg(test)]
pub(crate) fn parse_csv(text: &str, sep: char) -> Vec<Vec<String>> {
    parse_csv_checked(text, sep).0
}

/// Detect the delimiter of a linked CSV/TSV file using quote-aware logical record scanning.
fn detect_separator(path: &str, text: &str, strict: bool) -> std::result::Result<char, String> {
    let ext = std::path::Path::new(path).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if ext == "txt" || ext == "tsv" {
        return Ok('\t');
    }
    let mut rec_counts: Vec<(usize, usize)> = Vec::new();
    let mut commas = 0usize;
    let mut semis = 0usize;
    let mut quoted = false;
    let mut field_start = true;
    let mut non_empty = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if rec_counts.len() >= 20 {
            break;
        }
        if quoted {
            non_empty = true;
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                } else {
                    quoted = false;
                }
            }
        } else if c == '"' && field_start {
            quoted = true;
            field_start = false;
            non_empty = true;
        } else if c == ',' {
            commas += 1;
            field_start = true;
            non_empty = true;
        } else if c == ';' {
            semis += 1;
            field_start = true;
            non_empty = true;
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            if non_empty {
                rec_counts.push((commas, semis));
            }
            commas = 0;
            semis = 0;
            field_start = true;
            non_empty = false;
        } else {
            field_start = false;
            non_empty = true;
        }
    }
    if non_empty && rec_counts.len() < 20 {
        rec_counts.push((commas, semis));
    }

    let any_comma = rec_counts.iter().any(|&(c, _)| c > 0);
    let any_semi = rec_counts.iter().any(|&(_, s)| s > 0);
    match (any_comma, any_semi) {
        (false, true) => Ok(';'),
        (true, false) | (false, false) => Ok(','),
        (true, true) => {
            let consistent = |pick_semi: bool| -> bool {
                let first = rec_counts.first().map(|&(c, s)| if pick_semi { s } else { c }).unwrap_or(0);
                first > 0 && rec_counts.len() >= 2 && rec_counts.iter().all(|&(c, s)| (if pick_semi { s } else { c }) == first)
            };
            match (consistent(false), consistent(true)) {
                (true, false) => Ok(','),
                (false, true) => Ok(';'),
                _ if strict => Err(format!("{path}: ambiguous CSV delimiter (contains both ',' and ';'); refusing write-back")),
                _ => Ok(','),
            }
        }
    }
}

/// The file to read for a data link of the drawing `st`: a path the user just `chosen` as given;
/// a path stored in the drawing through [`crate::doc_path::resolve`], and then only as the file
/// system finds it (`..` and links followed) in the drawing's `folder`
/// ([`crate::doc_path::drawing_folder`]) or below it, or when the user linked that same file since
/// the drawing was opened ([`DocState::chosen_links`]).
fn link_file(id: &str, path: &str, st: &DocState, folder: Option<&std::path::Path>, chosen: bool) -> Result<std::path::PathBuf> {
    if chosen {
        return Ok(std::path::PathBuf::from(path));
    }
    let host = st.path.as_deref().map(std::path::Path::new);
    let file = crate::doc_path::resolve(path, host).map_err(|r| bad(id, format!("{path}: not opened, {r}")))?;
    if cfg!(target_arch = "wasm32") {
        // Nothing is read there; [`read_link`] says so.
        return Ok(file);
    }
    // The automation roots first: outside them nothing about the file is asked.
    crate::file_access::check_read(&file).map_err(|e| bad(id, e))?;
    let real = std::fs::canonicalize(&file).map_err(|e| bad(id, format!("{path}: {e}")))?;
    // Whole components: `plans-old` is not in `plans`.
    if folder.is_some_and(|f| real.starts_with(f)) || st.chosen_links.contains_key(&real) {
        // Read where it was checked, not through the links again.
        return Ok(real);
    }
    Err(bad(id, format!("{path}: not read, the file is outside the drawing's folder; link it with DATALINK to read it")))
}

/// Remember `real` (resolved), the file of a link the user just gave, as theirs to read for the
/// drawing `st`, as its latest choice. At [`MAX_CHOSEN_LINKS`] files a new one makes room by
/// dropping the file chosen longest ago.
fn remember_link(st: &mut DocState, real: std::path::PathBuf) {
    let links = &mut st.chosen_links;
    let latest = links.values().max().map_or(0, |n| n.saturating_add(1));
    if links.len() >= MAX_CHOSEN_LINKS
        && !links.contains_key(&real)
        && let Some(oldest) = links.iter().min_by_key(|(_, n)| **n).map(|(p, _)| p.clone())
    {
        links.remove(&oldest);
    }
    links.insert(real, latest);
}

fn is_xlsx_or_xlsm(path: impl AsRef<std::path::Path>) -> bool {
    path.as_ref().extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsx") || e.eq_ignore_ascii_case("xlsm"))
}

fn is_xlsm(path: impl AsRef<std::path::Path>) -> bool {
    path.as_ref().extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsm"))
}

fn decode_utf8_bom_strict(bytes: &[u8]) -> std::result::Result<String, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "linked file is not valid UTF-8".to_string())?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text).to_owned())
}

#[cfg(not(target_arch = "wasm32"))]
static WRITE_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

#[cfg(not(target_arch = "wasm32"))]
fn write_lock_for(path: &Path) -> Arc<Mutex<()>> {
    let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut map = WRITE_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    map.entry(key).or_insert_with(|| Arc::new(Mutex::new(()))).clone()
}

#[cfg(not(target_arch = "wasm32"))]
fn file_stamp(path: &Path) -> std::io::Result<(u64, Option<SystemTime>)> {
    let meta = std::fs::metadata(path)?;
    Ok((meta.len(), meta.modified().ok()))
}

/// Read a linked file's raw bytes through the host (natively the file system; not on the web).
fn read_link_bytes(id: &str, file: &std::path::Path) -> Result<Vec<u8>> {
    let path = file.display();
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::file_access::check_read(file).map_err(|e| bad(id, e))?;
        // The limit is enforced on the bytes read, not on reported metadata, so a device or FIFO
        // that misreports its length can't be buffered to EOF.
        crate::capped_read::read_capped(file, MAX_LINK_BYTES).map_err(|e| bad(id, format!("{path}: {e}")))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        Err(bad(id, "data links can't read files in the browser"))
    }
}

/// Read a linked text file strictly as UTF-8 with BOM stripped.
#[cfg(test)]
fn read_link(id: &str, file: &std::path::Path) -> Result<String> {
    decode_utf8_bom_strict(&read_link_bytes(id, file)?).map_err(|e| bad(id, format!("{}: {e}", file.display())))
}

/// Put `data` into `t` from row `start`: the table gets exactly the rows and columns needed.
pub(crate) fn fill(t: &mut Table, start: usize, data: &[Vec<String>]) {
    let cols = data.iter().map(Vec::len).max().unwrap_or(1).clamp(1, MAX_COLS);
    let start = start.min(t.cells.len());
    let rows = (start + data.len().max(1)).min(MAX_ROWS);
    let row_h = t.row_heights.last().copied().unwrap_or(t.text_height * 5.0 / 3.0);
    let col_w = t.col_widths.last().copied().unwrap_or(2.5);
    // Keep merges above the data, cut at the new size.
    let a: Vec<_> = anchors(t).into_iter().filter(|(r, ..)| *r < start).collect();
    t.row_heights.resize(rows, row_h);
    t.col_widths.resize(cols, col_w);
    t.cells.resize_with(rows, Vec::new);
    t.row_styles.truncate(rows);
    for row in &mut t.cells {
        row.resize_with(cols, TableCell::default);
    }
    for (i, row) in t.cells.iter_mut().enumerate().skip(start) {
        let src = data.get(i - start);
        for (c, cell) in row.iter_mut().enumerate() {
            *cell = TableCell {
                text: src.and_then(|r| r.get(c)).cloned().unwrap_or_default(),
                style: std::mem::take(&mut cell.style),
                ..TableCell::default()
            };
        }
    }
    set_anchors(t, &a);
    // A title merged across the table stays across.
    if t.title
        && start > 0
        && let Some(cell) = t.cells.first_mut().and_then(|r| r.first_mut())
    {
        cell.merged = (cols > 1).then_some((1, cols as u32));
    }
}

/// Re-read the linked file (or re-run a live `DATAEXTRACTION`) for table `h`.
fn update(s: &mut Session, h: Handle, folder: Option<&std::path::Path>, chosen: bool) -> Result<(usize, usize)> {
    let id = "datalinkupdate";
    let link = match s.doc()?.entity(h).map(|e| &e.kind) {
        Some(EntityKind::Table(t)) => t.data_link.clone().ok_or_else(|| bad(id, "the table has no data link"))?,
        _ => return Err(bad(id, "object is not a table")),
    };
    if link.extraction.is_some() {
        return crate::cmd::blocks::extract::refresh_extraction_table(s, h, &link);
    }
    let file = link_file(id, &link.path, s.state()?, folder, chosen)?;
    let bytes = read_link_bytes(id, &file)?;
    if chosen && let Ok(real) = std::fs::canonicalize(&file) {
        remember_link(s.state_mut()?, real);
    }
    let avail_rows = MAX_ROWS.saturating_sub(link.start_row);
    let data = if is_xlsx_or_xlsm(&file) || is_xlsx_or_xlsm(&link.path) {
        let sheet = crate::xlsx::read_xlsx(&bytes, link.sheet.as_deref(), link.range.as_deref(), avail_rows, MAX_COLS)
            .map_err(|e| bad(id, format!("{}: {e}", link.path)))?;
        sheet.rows
    } else {
        let text = decode_utf8_bom_strict(&bytes).map_err(|e| bad(id, format!("{}: {e}", link.path)))?;
        let sep = detect_separator(&link.path, &text, false).map_err(|e| bad(id, e))?;
        parse_csv_checked_bounded(&text, sep, avail_rows, MAX_COLS).0
    };
    let mut size = (0, 0);
    edit(s, &json!({ "handle": h.hex() }), id, |t| {
        fill(t, link.start_row, &data);
        size = (t.cells.len(), t.col_widths.len());
        Ok(())
    })?;
    if s.doc()?.entity(h).is_some_and(|e| matches!(&e.kind, EntityKind::Table(t) if t.cells.iter().flatten().any(|c| c.formula.is_some()))) {
        let _ = super::recalc(s, Some(vec![h]));
    }
    Ok(size)
}

/// Extract display cells from `t` starting at `start_row` for write-back.
fn table_write_rows(t: &Table, start_row: usize) -> Vec<Vec<String>> {
    let cov = cadcraft_render::table_covered(t);
    let rows = t.row_heights.len().min(t.cells.len()).min(MAX_ROWS);
    let cols = t.col_widths.len().min(MAX_COLS);
    let start = start_row.min(rows);
    (start..rows)
        .map(|r| {
            (0..cols)
                .map(|c| {
                    let covered = cov.get(r).and_then(|v| v.get(c)).copied().unwrap_or(false);
                    if covered { String::new() } else { t.cells.get(r).and_then(|row| row.get(c)).map(|x| x.text.clone()).unwrap_or_default() }
                })
                .collect()
        })
        .collect()
}

/// Write table `h`'s linked cells back to its CSV/TSV or `.xlsx` file.
fn write_back(s: &mut Session, h: Handle, folder: Option<&std::path::Path>) -> Result<()> {
    let id = "datalinkupdate";
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (s, h, folder, id);
        return Err(bad(id, "data links can't write files in the browser"));
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (link, table) = match s.doc()?.entity(h).map(|e| &e.kind) {
            Some(EntityKind::Table(t)) => {
                let link = t.data_link.clone().ok_or_else(|| bad(id, "the table has no data link"))?;
                (link, t.clone())
            }
            _ => return Err(bad(id, "object is not a table")),
        };
        if link.extraction.is_some() || link.path.trim().is_empty() {
            return Err(bad(id, "live extraction tables cannot be written back to a data link file; use TABLEEXPORT instead"));
        }
        let file = link_file(id, &link.path, s.state()?, folder, false)?;
        if is_xlsm(&file) || is_xlsm(&link.path) {
            return Err(bad(id, "write-back to macro-enabled .xlsm files is not supported; link or export an .xlsx file instead"));
        }
        crate::file_access::check_write(&file).map_err(|e| bad(id, e))?;
        let file_lock = write_lock_for(&file);
        let _guard = file_lock.lock().unwrap_or_else(|e| e.into_inner());
        let stamp_before = file_stamp(&file).map_err(|e| bad(id, format!("{}: {e}", file.display())))?;
        let existing = read_link_bytes(id, &file)?;
        let rows = table_write_rows(&table, link.start_row);
        let avail_rows = MAX_ROWS.saturating_sub(link.start_row);
        if is_xlsx_or_xlsm(&file) || is_xlsx_or_xlsm(&link.path) {
            if let Some(ref range_str) = link.range {
                let rng = crate::xlsx::parse_a1_range(range_str).map_err(|e| bad(id, format!("{}: {e}", link.path)))?;
                let cap_rows = rng.end_row.saturating_sub(rng.start_row).saturating_add(1);
                let cap_cols = rng.end_col.saturating_sub(rng.start_col).saturating_add(1);
                let max_row_cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                if rows.len() > cap_rows || max_row_cols > cap_cols {
                    return Err(bad(
                        id,
                        format!("{}: table data ({}x{max_row_cols}) exceeds linked range ({cap_rows}x{cap_cols})", link.path, rows.len()),
                    ));
                }
            }
            let existing_sheet = crate::xlsx::read_xlsx(&existing, link.sheet.as_deref(), link.range.as_deref(), avail_rows, MAX_COLS)
                .map_err(|e| bad(id, format!("{}: {e}", link.path)))?;
            if existing_sheet.truncated {
                let msg = if link.range.as_deref().is_none_or(|r| r.trim().is_empty()) {
                    format!(
                        "{}: linked worksheet exceeds table data capacity ({avail_rows}x{MAX_COLS}); specify a target range before writing back",
                        link.path
                    )
                } else {
                    format!(
                        "{}: linked range exceeds table data capacity ({avail_rows}x{MAX_COLS}); refusing write-back to avoid data loss",
                        link.path
                    )
                };
                return Err(bad(id, msg));
            }
            let xlsx_rows: Vec<Vec<crate::xlsx::XlsxCell>> =
                rows.iter().map(|r| r.iter().map(|t| crate::xlsx::XlsxCell::from_table_text(t)).collect()).collect();
            let updated = crate::xlsx::write_back_xlsx(Some(&existing), link.sheet.as_deref(), link.range.as_deref(), &xlsx_rows)
                .map_err(|e| bad(id, format!("{}: {e}", link.path)))?;
            let stamp_after = file_stamp(&file).map_err(|e| bad(id, format!("{}: {e}", file.display())))?;
            if stamp_after != stamp_before {
                return Err(bad(id, format!("{}: source file changed on disk during write-back", link.path)));
            }
            crate::atomic_write::write_atomic(&file, &updated).map_err(|e| bad(id, format!("{}: {e}", file.display())))?;
        } else {
            let text_existing = decode_utf8_bom_strict(&existing).map_err(|e| bad(id, format!("{}: {e}", link.path)))?;
            let sep = detect_separator(&link.path, &text_existing, true).map_err(|e| bad(id, e))?;
            let (_, truncated) = parse_csv_checked_bounded(&text_existing, sep, avail_rows, MAX_COLS);
            if truncated {
                return Err(bad(
                    id,
                    format!(
                        "{}: linked file exceeds table data capacity ({avail_rows} rows or {MAX_COLS} columns); refusing write-back to avoid data loss",
                        link.path
                    ),
                ));
            }
            let sep_str = sep.to_string();
            let mut out = String::new();
            for row in &rows {
                let line: Vec<String> = row.iter().map(|c| super::cells::csv_field(c, sep)).collect();
                out.push_str(&line.join(&sep_str));
                out.push_str("\r\n");
            }
            let stamp_after = file_stamp(&file).map_err(|e| bad(id, format!("{}: {e}", file.display())))?;
            if stamp_after != stamp_before {
                return Err(bad(id, format!("{}: source file changed on disk during write-back", link.path)));
            }
            crate::atomic_write::write_atomic(&file, out.as_bytes()).map_err(|e| bad(id, format!("{}: {e}", file.display())))?;
        }
        Ok(())
    }
}

fn format_canonical_range(rng: crate::xlsx::CellRange) -> String {
    if rng.start_row == rng.end_row && rng.start_col == rng.end_col {
        crate::xlsx::format_a1_ref(rng.start_row, rng.start_col)
    } else {
        format!("{}:{}", crate::xlsx::format_a1_ref(rng.start_row, rng.start_col), crate::xlsx::format_a1_ref(rng.end_row, rng.end_col))
    }
}

fn run_datalink(s: &mut Session, p: &Value) -> Result<Value> {
    let id = "datalink";
    if bool_or(p, "remove", false) {
        edit(s, p, id, |t| {
            t.data_link = None;
            Ok(())
        })?;
        return Ok(json!({ "removed": true }));
    }
    let path = str_param(p, "path")
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .ok_or_else(|| bad(id, "`path` of a CSV or .xlsx file is required"))?
        .to_string();
    let sheet = str_param(p, "sheet").map(str::trim).filter(|x| !x.is_empty()).map(|x| x.chars().take(255).collect::<String>());
    let range = match str_param(p, "range").map(str::trim).filter(|x| !x.is_empty()) {
        Some(r) => {
            let rng = crate::xlsx::parse_a1_range(r).map_err(|e| bad(id, e))?;
            Some(format_canonical_range(rng))
        }
        None => None,
    };
    let h = table_handle(s, p, id)?;
    let start_row = {
        let t = match s.doc()?.entity(h).map(|e| &e.kind) {
            Some(EntityKind::Table(t)) => t,
            _ => return Err(bad(id, "object is not a table")),
        };
        let row_cap = t.row_heights.len().min(t.cells.len()).min(MAX_ROWS);
        usize_param(p, "startRow").unwrap_or(usize::from(t.title)).min(row_cap)
    };

    // Read and validate the replacement source before mutating the active link or table.
    let file = link_file(id, &path, s.state()?, None, true)?;
    let bytes = read_link_bytes(id, &file)?;
    let avail_rows = MAX_ROWS.saturating_sub(start_row);
    let data = if is_xlsx_or_xlsm(&file) || is_xlsx_or_xlsm(&path) {
        crate::xlsx::read_xlsx(&bytes, sheet.as_deref(), range.as_deref(), avail_rows, MAX_COLS)
            .map(|sheet| sheet.rows)
            .map_err(|e| bad(id, format!("{path}: {e}")))?
    } else {
        let text = decode_utf8_bom_strict(&bytes).map_err(|e| bad(id, format!("{path}: {e}")))?;
        let sep = detect_separator(&path, &text, false).map_err(|e| bad(id, e))?;
        parse_csv_checked_bounded(&text, sep, avail_rows, MAX_COLS).0
    };

    if let Ok(real) = std::fs::canonicalize(&file) {
        remember_link(s.state_mut()?, real);
    }
    let mut size = (0, 0);
    edit(s, &json!({ "handle": h.hex() }), id, |t| {
        t.data_link = Some(DataLink { path: path.clone(), start_row, sheet: sheet.clone(), range: range.clone(), extraction: None });
        fill(t, start_row, &data);
        size = (t.cells.len(), t.col_widths.len());
        Ok(())
    })?;
    if s.doc()?.entity(h).is_some_and(|e| matches!(&e.kind, EntityKind::Table(t) if t.cells.iter().flatten().any(|c| c.formula.is_some()))) {
        let _ = super::recalc(s, Some(vec![h]));
    }
    Ok(json!({ "handle": h.hex(), "rows": size.0, "cols": size.1 }))
}

fn run_update(s: &mut Session, p: &Value) -> Result<Value> {
    let id = "datalinkupdate";
    let direction = match str_param(p, "direction").map(|d| d.trim().to_ascii_lowercase()) {
        None => "read".to_string(),
        Some(d) if d == "read" || d == "write" => d,
        Some(other) => return Err(bad(id, format!("invalid direction {other:?} (expected \"read\" or \"write\")"))),
    };
    let explicit_handles = p.get("handles").filter(|v| !v.is_null());
    let explicit_handle = p.get("handle").filter(|v| !v.is_null());
    let given: Option<Vec<Handle>> = if let Some(val) = explicit_handles {
        let arr = val.as_array().ok_or_else(|| bad(id, "`handles` must be an array of hex handle strings"))?;
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let h = item.as_str().and_then(Handle::parse_hex).ok_or_else(|| bad(id, format!("invalid handle in `handles`: {item}")))?;
            out.push(h);
        }
        Some(out)
    } else if let Some(val) = explicit_handle {
        let h = val.as_str().and_then(Handle::parse_hex).ok_or_else(|| bad(id, format!("invalid `handle`: {val}")))?;
        Some(vec![h])
    } else {
        None
    };
    let hs: Vec<Handle> = {
        let d = s.doc()?;
        match given {
            Some(hs) => {
                hs.into_iter().filter(|h| matches!(d.entity(*h).map(|e| &e.kind), Some(EntityKind::Table(t)) if t.data_link.is_some())).collect()
            }
            None => std::iter::once(&d.model)
                .chain(d.layouts.iter().map(|l| &l.entities))
                .flat_map(|st| st.iter())
                .filter(|e| matches!(&e.kind, EntityKind::Table(t) if t.data_link.is_some()))
                .map(|e| e.handle)
                .collect(),
        }
    };
    let mut updated = 0;
    let mut errors = Vec::new();
    // Resolved once for every table, and only when there is one.
    let folder = if hs.is_empty() { None } else { crate::doc_path::drawing_folder(s.state()?.path.as_deref().map(std::path::Path::new)) };
    for h in hs {
        let res = if direction == "write" { write_back(s, h, folder.as_deref()) } else { update(s, h, folder.as_deref(), false).map(|_| ()) };
        match res {
            Ok(()) => updated += 1,
            Err(e) => errors.push(e.to_string()),
        }
    }
    let mut msg = format!("{updated} data link(s) updated ({direction}).");
    for e in &errors {
        msg.push('\n');
        msg.push_str(e);
    }
    Ok(json!({ "updated": updated, "direction": direction, "errors": errors, "message": msg }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A linked path naming an endless device is refused instead of buffered to EOF.
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    fn link_to_endless_device_is_rejected() {
        let dev = std::path::Path::new("/dev/zero");
        if dev.exists() {
            assert!(read_link("datalink", dev).is_err());
        }
    }

    /// Whether the drawing `st` remembers `file` as linked by the user.
    fn remembered(st: &DocState, file: &std::path::Path) -> bool {
        st.chosen_links.contains_key(file)
    }

    /// However many files the user links, the drawing remembers at most [`MAX_CHOSEN_LINKS`] of
    /// them: the ones linked last, a file linked again counting as just linked.
    #[test]
    fn remembered_links_are_the_most_recent_ones() {
        let mut st = DocState::new(cadcraft_doc::Drawing::new_metric(), "t", None);
        let file = |i: usize| std::path::PathBuf::from(format!("/data/{i}.csv"));
        for i in 0..MAX_CHOSEN_LINKS {
            remember_link(&mut st, file(i));
        }
        // Linked again at the bound, the second file drops nothing and becomes the newest, so two
        // new files make room by dropping the first and the third.
        remember_link(&mut st, file(1));
        assert_eq!(st.chosen_links.len(), MAX_CHOSEN_LINKS);
        assert!(remembered(&st, &file(0)));
        remember_link(&mut st, file(MAX_CHOSEN_LINKS));
        remember_link(&mut st, file(MAX_CHOSEN_LINKS + 1));
        assert!([1, MAX_CHOSEN_LINKS, MAX_CHOSEN_LINKS + 1].iter().all(|&i| remembered(&st, &file(i))));
        assert!(!remembered(&st, &file(0)) && !remembered(&st, &file(2)));
        // After many more, the ones linked last are the ones remembered.
        let end = 2 * MAX_CHOSEN_LINKS + 10;
        for i in MAX_CHOSEN_LINKS + 2..end {
            remember_link(&mut st, file(i));
        }
        assert_eq!(st.chosen_links.len(), MAX_CHOSEN_LINKS, "the bound is reached, not a smaller one");
        assert!((end - MAX_CHOSEN_LINKS..end).all(|i| remembered(&st, &file(i))));
    }

    #[test]
    fn csv_parsing() {
        assert_eq!(parse_csv("a,b\r\n\"c,d\",\"e\"\"f\"\n", ','), vec![vec!["a", "b"], vec!["c,d", "e\"f"]]);
        assert_eq!(parse_csv("x;y", ';'), vec![vec!["x", "y"]]);
        assert_eq!(parse_csv("", ','), Vec::<Vec<String>>::new());
        let wide = ",".repeat(10_000);
        assert_eq!(parse_csv(&wide, ',').first().map(Vec::len), Some(MAX_COLS));
        let tall = "1\n".repeat(10_000);
        assert_eq!(parse_csv(&tall, ',').len(), MAX_ROWS);
        assert_eq!(detect_separator("a.tsv", "x,y", false).unwrap(), '\t');
        assert_eq!(detect_separator("a.csv", "x;y", false).unwrap(), ';');
        assert_eq!(parse_csv("\"\"\n\"\"", ','), vec![vec![""], vec![""]]);
        assert!(detect_separator("a.csv", "a;b\n\"x,y\";z\n", true).is_ok());
        assert_eq!(detect_separator("a.csv", "a;b\n\"x,y\";z\n", true).unwrap(), ';');
        assert!(detect_separator("a.csv", "a,b;c\nd;e,f\n", true).is_err());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn link_strips_utf8_bom() {
        let path = std::env::temp_dir().join(format!("cadcraft_bom_link_{}.csv", std::process::id()));
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(b"\"Item, name\",Qty\r\nBolt,4\r\n");
        std::fs::write(&path, bytes).expect("write temp csv");
        let text = read_link("datalink", &path);
        let _ = std::fs::remove_file(&path);
        let text = text.expect("read link");
        let rows = parse_csv(&text, detect_separator("bom.csv", &text, false).unwrap());
        assert_eq!(rows, vec![vec!["Item, name", "Qty"], vec!["Bolt", "4"]]);
    }

    #[test]
    fn parse_csv_checked_reports_truncation_and_csv_safe_text_preserves_formulas() {
        let wide = ",".repeat(MAX_COLS + 5);
        assert!(parse_csv_checked(&wide, ',').1);
        assert_eq!(super::super::cells::csv_safe_field("=cmd|x", ',', false), "'=cmd|x");
        assert_eq!(super::super::cells::csv_safe_field("=SUM(A1:A2)", ',', true), "=SUM(A1:A2)");
        assert_eq!(super::super::cells::csv_safe_field("-42.5", ',', false), "-42.5");
    }
}
