//! Row heights that hold the text of their cells.

use cadcraft_doc::{Drawing, EntityKind, Handle, Table, TableCell, TableStyle};
use cadcraft_geom::Vec2;
use cadcraft_render::{TableText, layout_table_text, table_covered, table_geometry, table_style_of};

use crate::cmd::blocks::refedit;

/// The scale of the table's text and margins relative to its style, as the renderer takes it.
fn style_scale(st: &TableStyle, t: &Table) -> f64 {
    Some(t.text_height / st.text_height).filter(|k| k.is_finite() && *k > 0.0).unwrap_or(1.0)
}

/// The height the text of a cell takes, wrapped as the renderer wraps it: its lines at MTEXT's
/// line spacing and the margins. Text with heights of its own can reach further than that.
fn needed_height(d: &Drawing, tx: TableText, margin_v: f64) -> f64 {
    let (height, attach) = (tx.height, tx.attach);
    let laid = layout_table_text(d, &TableText { at: Vec2::ZERO, ..tx });
    let (lo, hi) = laid.strokes.iter().flatten().fold((0.0_f64, 0.0_f64), |(lo, hi), p| (lo.min(p.y), hi.max(p.y)));
    let reach = match attach {
        1..=3 => margin_v - lo,
        4..=6 => 2.0 * hi.max(-lo),
        _ => margin_v + hi,
    };
    (height * (laid.lines.len().max(1) as f64 * 5.0 / 3.0) + 2.0 * margin_v).max(reach)
}

/// Make each of `rows` at least as tall as the text of its cells. A cell merged over several rows
/// adds what it lacks to its last row. No row shrinks.
pub(crate) fn fit_rows(d: &Drawing, t: &mut Table, rows: impl IntoIterator<Item = usize>) {
    let mut wanted = vec![false; t.row_heights.len()];
    for r in rows {
        if let Some(w) = wanted.get_mut(r) {
            *w = true;
        }
    }
    if !wanted.contains(&true) {
        return;
    }
    let st = table_style_of(d, t);
    let scale = style_scale(&st, t);
    // The table in one piece: a break would cut the merged cells it crosses.
    let whole = Table { breaks: None, ..t.clone() };
    let mut texts: Vec<(usize, usize, TableText)> = table_geometry(d, &whole)
        .texts
        .into_iter()
        .filter_map(|tx| {
            let merged = t.cells.get(tx.row)?.get(tx.col)?.merged;
            let span = merged.map_or(1, |(rows, _)| rows.max(1) as usize).min(wanted.len().saturating_sub(tx.row));
            let end = tx.row + span;
            wanted.get(tx.row..end)?.contains(&true).then_some((end, span, tx))
        })
        .collect();
    // A merged cell comes after every cell that can still grow one of its rows.
    texts.sort_by_key(|(end, span, _)| (*end, *span));
    for (end, _, tx) in texts {
        let margin_v = (st.cell_style(t.cell_style_name(tx.row, tx.col)).margin_v * scale).max(0.0);
        let first = tx.row;
        let needed = needed_height(d, tx, margin_v);
        let Some((last, above)) = t.row_heights.get_mut(first..end).and_then(<[f64]>::split_last_mut) else { continue };
        let needed = needed - above.iter().sum::<f64>();
        if needed.is_finite() && needed > *last {
            *last = needed;
        }
    }
}

/// [`fit_rows`] for every row.
pub(crate) fn fit_all_rows(d: &Drawing, t: &mut Table) {
    fit_rows(d, t, 0..t.row_heights.len());
}

/// The rows with a cell that draws text and that `test` picks. A cell covered by a merge draws none.
fn rows_drawing(t: &Table, test: impl Fn(&TableCell, &str) -> bool) -> Vec<usize> {
    let covered = table_covered(t);
    let covered = |r: usize, c: usize| covered.get(r).and_then(|row| row.get(c)).copied().unwrap_or(false);
    let picked = |r: usize, c: usize, cell: &TableCell| !cell.text.is_empty() && !covered(r, c) && test(cell, t.cell_style_name(r, c));
    t.cells.iter().enumerate().filter(|(r, row)| row.iter().enumerate().any(|(c, cell)| picked(*r, c, cell))).map(|(r, _)| r).collect()
}

/// The rows of `t` with text whose height can differ between the table styles `old` and `new`.
pub(crate) fn rows_resized_by(t: &Table, old: &TableStyle, new: &TableStyle) -> Vec<usize> {
    if old == new {
        return Vec::new();
    }
    let (old_k, new_k) = (style_scale(old, t), style_scale(new, t));
    let same = |a: f64, b: f64| (a * old_k - b * new_k).abs() <= 1e-9 * (a * old_k).abs();
    rows_drawing(t, |cell, name| {
        let (a, b) = (old.cell_style(name), new.cell_style(name));
        let own = cell.text_height.filter(|h| h.is_finite() && *h > 0.0);
        !a.text_style.eq_ignore_ascii_case(&b.text_style)
            || !same(own.unwrap_or(a.text_height), own.unwrap_or(b.text_height))
            || !same(a.margin_h, b.margin_h)
            || !same(a.margin_v, b.margin_v)
            // Lines with heights of their own reach differently from the top, middle or bottom.
            || (cell.text.contains('\\') && a.align.clamp(1, 9).div_ceil(3) != b.align.clamp(1, 9).div_ceil(3))
    })
}

/// Replace the tables in model and paper space that `next` returns another version of. While a
/// reference is edited in place, a table outside the working set stays as it is.
pub(crate) fn edit_tables(d: &mut Drawing, next: impl Fn(&Drawing, &Table) -> Option<Table>) {
    let edits: Vec<(Handle, Table)> = std::iter::once(&d.model)
        .chain(d.layouts.iter().map(|l| &l.entities))
        .flat_map(|st| st.iter())
        .filter_map(|e| {
            let EntityKind::Table(t) = &e.kind else { return None };
            if refedit::locked(d, e.handle) { None } else { Some((e.handle, next(d, t)?)) }
        })
        .collect();
    for (h, t) in edits {
        let _ = d.modify_entity(h, |e| e.kind = EntityKind::Table(t));
    }
}

/// Grow the rows whose text uses the text style `name`, after it changed.
pub(crate) fn refit_text_style(d: &mut Drawing, name: &str) {
    edit_tables(d, |d, t| {
        let st = table_style_of(d, t);
        let rows = rows_drawing(t, |_, cell_style| st.cell_style(cell_style).text_style.eq_ignore_ascii_case(name));
        let mut next = t.clone();
        fit_rows(d, &mut next, rows);
        (next.row_heights != t.row_heights).then_some(next)
    });
}
