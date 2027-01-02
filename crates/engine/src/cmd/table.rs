//! TABLE: create tables and edit cells, rows, columns and merges; cell styles, formulas
//! (`formula`), TABLEDIT and TABLEEXPORT (`cells`).

mod breaks;
mod cells;
mod fit;
pub(crate) mod formula;
mod paste;

pub(crate) use cells::{recalc, restyle_tables, tablestyle_cell_style};
use fit::{edit_tables, rows_resized_by};
pub(crate) use fit::{fit_all_rows, fit_rows, refit_text_style};
pub use paste::{MAX_PASTE_CELLS, is_tsv_table, parse_tsv, tsv_over_limit};

use cadcraft_doc::{EntityKind, Handle, Table, TableCell};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use super::helpers::v3;
use super::props::LeftOut;
use super::{CommandSpec, bad, point_req, size_param, str_param};

use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

/// Caps for hostile parameters.
const MAX_ROWS: usize = 2000;
const MAX_COLS: usize = 200;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("table", "Table...", run_table)
            .menu(&["Draw", "Table..."])
            .alias(&["tb"])
            .params("{at: [x,y], rows (data rows), cols, rowHeight?, colWidth? (a number, or one width per column), cells?: [[text]], title?: text, header?: [text]}")
            .interactive(|s| Ok(Box::new(TableM::new(s)))),
        CommandSpec::new("table.set", "Set Table Cell", run_set)
            .params("{handle, row, col, text? (text starting with = is a formula), formula?: \"=Sum(A2:A5)\"}"),
        CommandSpec::new("table.insertrow", "Insert Row", run_insert_row).params("{handle, row? (insert before; default: append), height?}"),
        CommandSpec::new("table.deleterow", "Delete Row", run_delete_row).params("{handle, row}"),
        CommandSpec::new("table.insertcol", "Insert Column", run_insert_col).params("{handle, col? (insert before; default: append), width?}"),
        CommandSpec::new("table.deletecol", "Delete Column", run_delete_col).params("{handle, col}"),
        CommandSpec::new("table.merge", "Merge Cells", run_merge).params("{handle, row, col, rows, cols}"),
        CommandSpec::new("table.unmerge", "Unmerge Cells", run_unmerge).params("{handle, row, col}"),
        CommandSpec::new("pastetable", "Paste Table", paste::run_pastetable)
            .params("{tsv: string, at?: [x,y], text_height?: number} → {handle, rows, cols}"),
    ]
    .into_iter()
    .chain(cells::specs())
    .chain(breaks::specs())
    .collect()
}

fn usize_param(p: &Value, key: &str) -> Option<usize> {
    p.get(key).and_then(Value::as_u64).and_then(|v| usize::try_from(v).ok())
}

fn style_of(s: &Session) -> cadcraft_doc::TableStyle {
    let Ok(d) = s.doc() else { return Default::default() };
    let cur = d.header.str("CTABLESTYLE", "Standard");
    d.table_styles.iter().find(|t| t.name.eq_ignore_ascii_case(&cur)).or(d.table_styles.first()).cloned().unwrap_or_default()
}

/// Build a table entity. `rows` data rows; a title row and a header row are added when given.
#[allow(clippy::too_many_arguments)]
pub fn make_table(
    st: &cadcraft_doc::TableStyle,
    at: Vec2,
    rows: usize,
    cols: usize,
    row_h: Option<f64>,
    col_widths: Option<&[f64]>,
    title: Option<&str>,
    header: Option<Vec<String>>,
    cells: &[Vec<String>],
) -> Table {
    let cols = cols.clamp(1, MAX_COLS);
    let rows = rows.clamp(if title.is_some() || header.is_some() { 0 } else { 1 }, MAX_ROWS);
    let th = st.text_height;
    let data_h = row_h.unwrap_or(th * 5.0 / 3.0 + 2.0 * st.margin);
    let mut t = Table {
        insert: v3(at),
        col_widths: col_widths.map_or_else(
            || vec![2.5; cols],
            |w| {
                // One width per column; a shorter list repeats its last width.
                let mut v: Vec<f64> = w.iter().copied().take(cols).collect();
                v.resize(cols, v.last().copied().unwrap_or(2.5));
                v
            },
        ),
        row_heights: Vec::new(),
        cells: Vec::new(),
        style: st.name.clone(),
        text_height: th,
        title: title.is_some(),
        header: header.is_some(),
        ..Table::default()
    };
    let empty_row = || vec![TableCell::default(); cols];
    if let Some(ti) = title {
        let mut r = empty_row();
        if let Some(c) = r.first_mut() {
            c.text = ti.to_string();
            c.merged = Some((1, cols as u32));
        }
        t.cells.push(r);
        t.row_heights.push(th * 1.4 * 5.0 / 3.0 + 2.0 * st.margin);
    }
    if let Some(h) = header {
        let mut r = empty_row();
        for (c, txt) in r.iter_mut().zip(h) {
            c.text = txt;
        }
        t.cells.push(r);
        t.row_heights.push(data_h);
    }
    for i in 0..rows {
        let mut r = empty_row();
        if let Some(src) = cells.get(i) {
            for (c, txt) in r.iter_mut().zip(src) {
                c.text = txt.clone();
            }
        }
        t.cells.push(r);
        t.row_heights.push(data_h);
    }
    t
}

/// The width of a cell holding `chars` characters `height` high between margins of `margin`.
pub(crate) fn text_col_width(chars: usize, height: f64, margin: f64) -> f64 {
    chars as f64 * height * 0.9 + 2.0 * margin + height
}

/// Make every column as wide as its longest text, header included; the title spans them all and is
/// left out.
pub(crate) fn fit_columns(t: &mut Table, st: &cadcraft_doc::TableStyle) {
    let title = usize::from(t.title);
    for (c, w) in t.col_widths.iter_mut().enumerate() {
        let chars = t.cells.iter().skip(title).filter_map(|r| r.get(c)).map(|v| v.text.chars().count()).max().unwrap_or(0).clamp(1, 80);
        *w = text_col_width(chars, st.text_height, st.margin);
    }
}

enum ColWidth {
    Uniform(f64),
    PerCol(Vec<f64>),
}

/// `colWidth`: a uniform positive size for every column or one positive size per column.
fn col_width_param(p: &Value) -> Result<Option<ColWidth>> {
    let positive = |x: &Value, msg: &str| -> Result<f64> { x.as_f64().filter(|w| w.is_finite() && *w > 0.0).ok_or_else(|| bad("table", msg)) };
    match p.get("colWidth") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) => {
            if a.is_empty() || a.len() > MAX_COLS {
                return Err(bad("table", format!("`colWidth` needs 1..={MAX_COLS} widths")));
            }
            let mut out = Vec::with_capacity(a.len());
            for x in a {
                out.push(positive(x, "`colWidth` widths must be positive numbers")?);
            }
            Ok(Some(ColWidth::PerCol(out)))
        }
        Some(v) => Ok(Some(ColWidth::Uniform(positive(v, "`colWidth` must be positive, or an array of positive widths")?))),
    }
}

fn run_table(s: &mut Session, p: &Value) -> Result<Value> {
    const KEYS: [&str; 8] = ["at", "rows", "cols", "rowHeight", "colWidth", "cells", "title", "header"];
    if let Some(obj) = p.as_object()
        && let Some(k) = obj.keys().find(|k| !KEYS.contains(&k.as_str()))
    {
        return Err(bad("table", format!("unknown parameter `{k}` (at, rows, cols, rowHeight, colWidth, cells, title, header)")));
    }
    let at = point_req("table", p, "at")?;
    // Counted as given and copied only once they fit: cutting them to the limits would lose text without a word.
    let given = p.get("cells").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let header: Option<Vec<String>> =
        p.get("header").and_then(Value::as_array).map(|a| a.iter().map(|v| v.as_str().unwrap_or("").to_string()).collect());
    let rows = usize_param(p, "rows").unwrap_or(given.len().max(1));
    let col_width = col_width_param(p)?;
    let data_cols = given.iter().filter_map(Value::as_array).map(Vec::len).chain(header.as_ref().map(Vec::len)).max().unwrap_or(0);
    let cols = match usize_param(p, "cols") {
        Some(c) => c,
        None if data_cols > 0 => data_cols,
        None => match &col_width {
            Some(ColWidth::PerCol(w)) => w.len(),
            _ => 1,
        },
    };
    if rows > MAX_ROWS || cols > MAX_COLS || cols == 0 {
        return Err(bad("table", format!("rows must be ≤ {MAX_ROWS} and columns 1..={MAX_COLS}")));
    }
    if given.len() > rows {
        return Err(bad("table", format!("`cells` has {} rows, exceeding `rows` ({rows})", given.len())));
    }
    if data_cols > cols {
        return Err(bad("table", format!("`cells` or `header` has {data_cols} columns, exceeding `cols` ({cols})")));
    }
    if let Some(ColWidth::PerCol(w)) = &col_width
        && w.len() != cols
    {
        return Err(bad("table", format!("`colWidth` gives {} widths but the table has {cols} columns", w.len())));
    }
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    let cells: Vec<Vec<String>> = given.iter().map(|r| r.as_array().map(|a| a.iter().map(text).collect()).unwrap_or_default()).collect();
    let row_height = size_param("table", p, "rowHeight", false)?;
    let col_widths_slice: Option<&[f64]> = match &col_width {
        None => None,
        Some(ColWidth::Uniform(w)) => Some(std::slice::from_ref(w)),
        Some(ColWidth::PerCol(v)) => Some(v.as_slice()),
    };
    let st = style_of(s);
    let mut t = make_table(&st, at, rows, cols, row_height, col_widths_slice, str_param(p, "title"), header, &cells);
    fit_all_rows(s.doc()?, &mut t);
    let h = s.add_entity(EntityKind::Table(t))?;
    Ok(json!({ "handle": h.hex() }))
}

/// The table `handle`, or else the selected table. A supplied `handle` that can't be read is an
/// error, never a silent fall back to the selection (like `targets`).
fn table_handle(s: &Session, p: &Value, id: &str) -> Result<Handle> {
    let explicit = match p.get("handle") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_str()
                .and_then(Handle::parse_hex)
                .or_else(|| v.as_u64().map(Handle))
                .ok_or_else(|| bad(id, format!("`handle`: {v} is not an object handle (a hex string such as \"1A2\")")))?,
        ),
    };
    explicit
        .or_else(|| {
            s.selection().into_iter().find(|h| s.doc().ok().and_then(|d| d.entity(*h)).is_some_and(|e| matches!(e.kind, EntityKind::Table(_))))
        })
        .ok_or_else(|| bad(id, "`handle` of a table is required"))
}

/// Modify the table `handle` with `f`, which returns the row indices whose layout may need
/// refitting.
fn edit(s: &mut Session, p: &Value, id: &str, f: impl FnOnce(&mut Table) -> std::result::Result<Vec<usize>, String>) -> Result<Value> {
    let h = table_handle(s, p, id)?;
    LeftOut::refuse(s, h)?;
    let mut t = match s.doc()?.entity(h).map(|e| &e.kind) {
        Some(EntityKind::Table(t)) => t.clone(),
        _ => return Err(bad(id, "object is not a table")),
    };
    normalize(&mut t);
    let mut rows = f(&mut t).map_err(|m| bad(id, m))?;
    let d = s.doc()?;
    let st = cadcraft_render::table_style_of(d, &t);
    rows.extend(formula::recalc(&mut t, &st));
    fit_rows(d, &mut t, rows);
    s.doc_mut()?.modify_entity(h, |e| e.kind = EntityKind::Table(t))?;
    Ok(json!({ "handle": h.hex() }))
}

/// Make the cell grid rows × cols.
fn normalize(t: &mut Table) {
    let rows = t.row_heights.len().min(MAX_ROWS);
    let cols = t.col_widths.len().min(MAX_COLS);
    t.row_heights.truncate(rows);
    t.col_widths.truncate(cols);
    t.cells.resize_with(rows, Vec::new);
    for r in &mut t.cells {
        r.resize_with(cols, TableCell::default);
    }
}

/// Merge anchors: (row, col, rows, cols).
fn anchors(t: &Table) -> Vec<(usize, usize, usize, usize)> {
    let mut out = Vec::new();
    for (r, row) in t.cells.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            if let Some((rs, cs)) = cell.merged {
                out.push((r, c, (rs as usize).max(1), (cs as usize).max(1)));
            }
        }
    }
    out
}

fn set_anchors(t: &mut Table, a: &[(usize, usize, usize, usize)]) {
    for row in &mut t.cells {
        for c in row.iter_mut() {
            c.merged = None;
        }
    }
    let (rows, cols) = (t.cells.len(), t.col_widths.len());
    for &(r, c, rs, cs) in a {
        let (rs, cs) = (rs.min(rows.saturating_sub(r)), cs.min(cols.saturating_sub(c)));
        if (rs > 1 || cs > 1)
            && let Some(cell) = t.cells.get_mut(r).and_then(|row| row.get_mut(c))
        {
            cell.merged = Some((rs as u32, cs as u32));
        }
    }
}

fn cell_at(p: &Value, t: &Table) -> std::result::Result<(usize, usize), String> {
    let r = usize_param(p, "row").ok_or("`row` is required")?;
    let c = usize_param(p, "col").ok_or("`col` is required")?;
    if r >= t.cells.len() || c >= t.col_widths.len() {
        return Err(format!("cell ({r}, {c}) is outside the {}×{} table", t.cells.len(), t.col_widths.len()));
    }
    Ok((r, c))
}

fn run_set(s: &mut Session, p: &Value) -> Result<Value> {
    let text = str_param(p, "text").unwrap_or("").to_string();
    // A formula: the `formula` parameter, or text starting with "=".
    let formula = match str_param(p, "formula") {
        Some(f) => Some(f.trim().to_string()),
        None => text.trim().starts_with('=').then(|| text.trim().to_string()),
    };
    if let Some(f) = &formula {
        let f = if f.starts_with('=') { f.clone() } else { format!("={f}") };
        formula::check(&f).map_err(|e| bad("table.set", format!("{e}: not a formula CADCraft can evaluate: {f}")))?;
    }
    edit(s, p, "table.set", |t| {
        let (r, c) = cell_at(p, t)?;
        // Writing into a covered cell writes its merge anchor.
        let (r, c) = anchors(t)
            .into_iter()
            .find(|&(ar, ac, rs, cs)| r >= ar && r < ar + rs && c >= ac && c < ac + cs)
            .map(|(ar, ac, ..)| (ar, ac))
            .unwrap_or((r, c));
        if let Some(cell) = t.cells.get_mut(r).and_then(|row| row.get_mut(c)) {
            match formula {
                Some(f) => cell.formula = Some(if f.starts_with('=') { f } else { format!("={f}") }),
                None => {
                    cell.formula = None;
                    cell.text = text;
                }
            }
        }
        Ok(vec![r])
    })
}

/// Move the references of every formula in `t` for a row/column insertion or deletion.
fn shift_formulas(t: &mut Table, shift: formula::Shift) {
    for cell in t.cells.iter_mut().flatten() {
        if let Some(f) = &mut cell.formula {
            *f = formula::shift_refs(f, shift);
        }
    }
}

/// The style of each row, by name.
fn row_style_names(t: &Table) -> Vec<String> {
    (0..t.cells.len()).map(|r| t.row_style(r).to_string()).collect()
}

/// The rows whose style is another than `before`, both numbered as they are now: the title and
/// header styles go by position, so a row put in or taken out can pass them on.
fn restyled_rows(t: &Table, before: &[String]) -> Vec<usize> {
    (0..t.cells.len()).filter(|&r| before.get(r).is_some_and(|b| b != t.row_style(r))).collect()
}

fn run_insert_row(s: &mut Session, p: &Value) -> Result<Value> {
    edit(s, p, "table.insertrow", |t| {
        if t.cells.len() >= MAX_ROWS {
            return Err("too many rows".into());
        }
        let r = usize_param(p, "row").unwrap_or(t.cells.len()).min(t.cells.len());
        let h = p.get("height").and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0);
        let h = h.or_else(|| t.row_heights.last().copied()).unwrap_or(t.text_height * 5.0 / 3.0);
        let a: Vec<_> = anchors(t)
            .into_iter()
            .map(|(ar, ac, rs, cs)| {
                if ar >= r {
                    (ar + 1, ac, rs, cs)
                } else if r < ar + rs {
                    (ar, ac, rs + 1, cs)
                } else {
                    (ar, ac, rs, cs)
                }
            })
            .collect();
        let mut styles = row_style_names(t);
        t.origin_mut().rows.insert(r, None);
        t.row_heights.insert(r, h);
        t.cells.insert(r, vec![TableCell::default(); t.col_widths.len()]);
        if r < t.row_styles.len() {
            t.row_styles.insert(r, String::new());
        }
        set_anchors(t, &a);
        shift_formulas(t, formula::Shift::InsertRow(r));
        styles.insert(r, t.row_style(r).to_string());
        Ok(restyled_rows(t, &styles))
    })
}

fn run_delete_row(s: &mut Session, p: &Value) -> Result<Value> {
    edit(s, p, "table.deleterow", |t| {
        let r = usize_param(p, "row").ok_or("`row` is required")?;
        if r >= t.cells.len() || t.cells.len() <= 1 {
            return Err("no such row (a table keeps at least one row)".into());
        }
        let mut a = Vec::new();
        let mut fit = Vec::new();
        for (ar, ac, rs, cs) in anchors(t) {
            if ar == r {
                // The anchor row goes: the merge (and its text) moves to the next row.
                if rs > 1 {
                    let text = t.cells.get(ar).and_then(|row| row.get(ac)).map(|c| c.text.clone()).unwrap_or_default();
                    if let Some(cell) = t.cells.get_mut(ar + 1).and_then(|row| row.get_mut(ac)) {
                        cell.text = text;
                    }
                    a.push((ar, ac, rs - 1, cs));
                    fit.push(ar);
                }
            } else if ar > r {
                a.push((ar - 1, ac, rs, cs));
            } else if r < ar + rs {
                a.push((ar, ac, rs - 1, cs));
                fit.push(ar);
            } else {
                a.push((ar, ac, rs, cs));
            }
        }
        let mut styles = row_style_names(t);
        styles.remove(r);
        t.origin_mut().rows.remove(r);
        t.row_heights.remove(r);
        t.cells.remove(r);
        if r < t.row_styles.len() {
            t.row_styles.remove(r);
        }
        if r == 0 {
            t.title = false;
        }
        set_anchors(t, &a);
        shift_formulas(t, formula::Shift::DeleteRow(r));
        fit.extend(restyled_rows(t, &styles));
        Ok(fit)
    })
}

fn run_insert_col(s: &mut Session, p: &Value) -> Result<Value> {
    edit(s, p, "table.insertcol", |t| {
        if t.col_widths.len() >= MAX_COLS {
            return Err("too many columns".into());
        }
        let c = usize_param(p, "col").unwrap_or(t.col_widths.len()).min(t.col_widths.len());
        let w = p.get("width").and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0).or_else(|| t.col_widths.last().copied()).unwrap_or(2.5);
        let a: Vec<_> = anchors(t)
            .into_iter()
            .map(|(ar, ac, rs, cs)| {
                if ac >= c {
                    (ar, ac + 1, rs, cs)
                } else if c < ac + cs {
                    (ar, ac, rs, cs + 1)
                } else {
                    (ar, ac, rs, cs)
                }
            })
            .collect();
        t.origin_mut().columns.insert(c, None);
        t.col_widths.insert(c, w);
        for row in &mut t.cells {
            row.insert(c.min(row.len()), TableCell::default());
        }
        set_anchors(t, &a);
        shift_formulas(t, formula::Shift::InsertCol(c));
        Ok(Vec::new())
    })
}

fn run_delete_col(s: &mut Session, p: &Value) -> Result<Value> {
    edit(s, p, "table.deletecol", |t| {
        let c = usize_param(p, "col").ok_or("`col` is required")?;
        if c >= t.col_widths.len() || t.col_widths.len() <= 1 {
            return Err("no such column (a table keeps at least one column)".into());
        }
        let mut a = Vec::new();
        let mut fit = Vec::new();
        for (ar, ac, rs, cs) in anchors(t) {
            if ac == c {
                if cs > 1 {
                    let text = t.cells.get(ar).and_then(|row| row.get(ac)).map(|x| x.text.clone()).unwrap_or_default();
                    if let Some(cell) = t.cells.get_mut(ar).and_then(|row| row.get_mut(ac + 1)) {
                        cell.text = text;
                    }
                    a.push((ar, ac, rs, cs - 1));
                    fit.push(ar);
                }
            } else if ac > c {
                a.push((ar, ac - 1, rs, cs));
            } else if c < ac + cs {
                a.push((ar, ac, rs, cs - 1));
                fit.push(ar);
            } else {
                a.push((ar, ac, rs, cs));
            }
        }
        t.origin_mut().columns.remove(c);
        t.col_widths.remove(c);
        for row in &mut t.cells {
            if c < row.len() {
                row.remove(c);
            }
        }
        set_anchors(t, &a);
        shift_formulas(t, formula::Shift::DeleteCol(c));
        Ok(fit)
    })
}

fn run_merge(s: &mut Session, p: &Value) -> Result<Value> {
    edit(s, p, "table.merge", |t| {
        let (r, c) = cell_at(p, t)?;
        let rs = usize_param(p, "rows").unwrap_or(1).max(1).min(t.cells.len() - r);
        let cs = usize_param(p, "cols").unwrap_or(1).max(1).min(t.col_widths.len() - c);
        if rs == 1 && cs == 1 {
            return Err("merge at least two cells (`rows` / `cols`)".into());
        }
        // Existing merges overlapping the range are absorbed; texts are joined into the anchor.
        let overlaps = |&(ar, ac, ars, acs): &(usize, usize, usize, usize)| ar < r + rs && r < ar + ars && ac < c + cs && c < ac + acs;
        let (absorbed, mut a): (Vec<_>, Vec<_>) = anchors(t).into_iter().partition(overlaps);
        // The cells of an absorbed merge outside the range are single cells again.
        let fit = absorbed.into_iter().flat_map(|(ar, _, ars, _)| ar..(ar + ars).min(t.cells.len())).chain([r]).collect();
        let mut texts = Vec::new();
        for rr in r..r + rs {
            for cc in c..c + cs {
                if let Some(cell) = t.cells.get_mut(rr).and_then(|row| row.get_mut(cc))
                    && !cell.text.is_empty()
                {
                    texts.push(std::mem::take(&mut cell.text));
                }
            }
        }
        if let Some(cell) = t.cells.get_mut(r).and_then(|row| row.get_mut(c)) {
            cell.text = texts.join(" ");
        }
        a.push((r, c, rs, cs));
        set_anchors(t, &a);
        Ok(fit)
    })
}

fn run_unmerge(s: &mut Session, p: &Value) -> Result<Value> {
    edit(s, p, "table.unmerge", |t| {
        let (r, c) = cell_at(p, t)?;
        let mut fit = Vec::new();
        let a: Vec<_> = anchors(t)
            .into_iter()
            .filter(|&(ar, ac, rs, cs)| {
                let hit = r >= ar && r < ar + rs && c >= ac && c < ac + cs;
                if hit {
                    fit.extend(ar..(ar + rs).min(t.cells.len()));
                }
                !hit
            })
            .collect();
        set_anchors(t, &a);
        Ok(fit)
    })
}

/// TABLE at the command line: columns, data rows, insertion point.
struct TableM {
    cols: Option<usize>,
    rows: Option<usize>,
    style: cadcraft_doc::TableStyle,
}

impl TableM {
    fn new(s: &Session) -> Self {
        TableM { cols: None, rows: None, style: style_of(s) }
    }
    fn table(&self, at: Vec2) -> Table {
        let cols = self.cols.unwrap_or(5);
        let rows = self.rows.unwrap_or(1);
        let title = self.style.title.then_some("");
        let header = self.style.header.then(|| vec![String::new(); cols]);
        make_table(&self.style, at, rows, cols, None, None, title, header, &[])
    }
}

impl Interactive for TableM {
    fn name(&self) -> &'static str {
        "TABLE"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match (self.cols, self.rows) {
            (None, _) => Prompt::new("Enter number of columns", Accept::NUMBER).default("5"),
            (Some(_), None) => Prompt::new("Enter number of data rows", Accept::NUMBER).default("1"),
            _ => Prompt::new("Specify insertion point", Accept::POINT),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let count = |i: &Input, max: usize| -> Option<usize> {
            let v = match i {
                Input::Text(t) => super::machines::number(t),
                _ => None,
            }?;
            (v.is_finite() && v >= 1.0 && v <= max as f64).then_some(v.round() as usize)
        };
        match (self.cols, self.rows, &i) {
            (_, _, Input::Cancel) => Ok(Step::Cancel),
            (None, _, Input::Enter) => {
                self.cols = Some(5);
                Ok(Step::Continue)
            }
            (None, _, _) => {
                match count(&i, MAX_COLS) {
                    Some(n) => self.cols = Some(n),
                    None => s.echo(format!("Requires an integer between 1 and {MAX_COLS}.")),
                }
                Ok(Step::Continue)
            }
            (Some(_), None, Input::Enter) => {
                self.rows = Some(1);
                Ok(Step::Continue)
            }
            (Some(_), None, _) => {
                match count(&i, MAX_ROWS) {
                    Some(n) => self.rows = Some(n),
                    None => s.echo(format!("Requires an integer between 1 and {MAX_ROWS}.")),
                }
                Ok(Step::Continue)
            }
            (Some(_), Some(_), Input::Point(p)) => {
                let mut t = self.table(*p);
                if let Ok(d) = s.doc() {
                    fit_all_rows(d, &mut t);
                }
                s.add_entity(EntityKind::Table(t))?;
                Ok(Step::Done)
            }
            (Some(_), Some(_), Input::Enter) => Ok(Step::Cancel),
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, _s: &Session, c: Vec2) -> Vec<EntityKind> {
        if self.cols.is_some() && self.rows.is_some() { vec![EntityKind::Table(self.table(c))] } else { Vec::new() }
    }
}
