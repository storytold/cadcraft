//! Row heights that hold the text of their cells.

use cadcraft_doc::{Drawing, EntityKind, Handle, Table};
use cadcraft_geom::Vec2;
use cadcraft_render::{TableText, layout_table_text, table_geometry, table_style_of};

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
    let scale = Some(t.text_height / st.text_height).filter(|k| k.is_finite() && *k > 0.0).unwrap_or(1.0);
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

/// [`fit_rows`] for the rows that `rows` picks of each table in model and paper space, after a style changed.
pub(crate) fn fit_tables(d: &mut Drawing, rows: impl Fn(&Drawing, &Table) -> Vec<usize>) {
    let grown: Vec<(Handle, Vec<f64>)> = std::iter::once(&d.model)
        .chain(d.layouts.iter().map(|l| &l.entities))
        .flat_map(|st| st.iter())
        .filter_map(|e| {
            let EntityKind::Table(t) = &e.kind else { return None };
            let rows = rows(d, t);
            if rows.is_empty() {
                return None;
            }
            let mut fitted = t.clone();
            fit_rows(d, &mut fitted, rows);
            (fitted.row_heights != t.row_heights).then_some((e.handle, fitted.row_heights))
        })
        .collect();
    for (h, heights) in grown {
        let _ = d.modify_entity(h, |e| {
            if let EntityKind::Table(t) = &mut e.kind {
                t.row_heights = heights;
            }
        });
    }
}
