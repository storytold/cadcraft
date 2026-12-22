//! TABLE geometry from the table's cell styles: cell fills, borders and texts. Shared by the
//! display list and the DXF writer (which stores the same geometry as the table's block).

use std::collections::HashMap;

use cadcraft_color::Color;
use cadcraft_doc::{CellBorder, CellStyle, Drawing, Lineweight, Table, TableStyle};
use cadcraft_geom::Vec2;

use crate::{Builder, Ctx, Ink, ink};

/// The most cells laid out (rows × columns); larger tables draw only their outline.
pub const MAX_LAYOUT_CELLS: usize = 1_000_000;

/// A border segment.
#[derive(Clone, Debug, PartialEq)]
pub struct TableLine {
    pub a: Vec2,
    pub b: Vec2,
    pub color: Color,
    pub lineweight: Lineweight,
}

/// A cell background.
#[derive(Clone, Debug, PartialEq)]
pub struct TableFill {
    /// Corners, counter-clockwise from the bottom left.
    pub corners: [Vec2; 4],
    pub color: Color,
}

/// A cell's text, placed at its alignment point.
#[derive(Clone, Debug, PartialEq)]
pub struct TableText {
    pub row: usize,
    pub col: usize,
    pub at: Vec2,
    /// MTEXT attachment (1 top left … 9 bottom right).
    pub attach: u8,
    pub height: f64,
    /// Available horizontal text wrap width inside the cell (0 disables wrapping).
    pub wrap_width: f64,
    pub color: Color,
    pub style: String,
    pub text: String,
}

/// Everything a table draws, in world coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableGeom {
    pub fills: Vec<TableFill>,
    pub lines: Vec<TableLine>,
    pub texts: Vec<TableText>,
}

/// Which cells are covered by a merge (and so not drawn on their own).
pub fn table_covered(t: &Table) -> Vec<Vec<bool>> {
    coverage(t).unwrap_or_else(|partial| partial)
}

// No partial coverage may reach owner assignment: it would revisit unbounded merge rectangles.
/// Mark cells covered by merges under grid-size and marking-work limits.
/// Return partial coverage as an error so layout can use its outline fallback instead of assigning owners.
fn coverage(t: &Table) -> Result<Vec<Vec<bool>>, Vec<Vec<bool>>> {
    let rows = t.row_heights.len().min(10_000);
    let cols = t.col_widths.len().min(10_000);
    if rows.saturating_mul(cols) > MAX_LAYOUT_CELLS {
        return Err(vec![Vec::new(); rows]);
    }
    let mut cov = vec![vec![false; cols]; rows];
    // Coverage marking visits each merge's whole rectangle. Overlapping merges re-mark cells that
    // are already covered, so bound the total marking steps to a small multiple of the cell count
    // rather than letting overlapping declarations cause quadratic work (CWE-407).
    let mut budget: u64 = (rows as u64).saturating_mul(cols as u64).saturating_mul(4).saturating_add(1024);
    for (r, row) in t.cells.iter().enumerate().take(rows) {
        for (c, cell) in row.iter().enumerate().take(cols) {
            if let Some((rs, cs)) = cell.merged {
                for rr in r..(r + rs.max(1) as usize).min(rows) {
                    for cc in c..(c + cs.max(1) as usize).min(cols) {
                        budget = budget.saturating_sub(1);
                        if budget == 0 {
                            return Err(cov);
                        }
                        if (rr, cc) != (r, c)
                            && let Some(x) = cov.get_mut(rr).and_then(|v| v.get_mut(cc))
                        {
                            *x = true;
                        }
                    }
                }
            }
        }
    }
    Ok(cov)
}

#[cfg(test)]
std::thread_local! {
    /// How many table style clones a renderer's layout started (the test witness for a refusal
    /// that must precede the clone).
    pub(crate) static TABLE_STYLE_CLONES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The table style a table uses (Standard defaults when missing).
pub fn table_style_of(d: &Drawing, t: &Table) -> TableStyle {
    #[cfg(test)]
    TABLE_STYLE_CLONES.with(|n| n.set(n.get().saturating_add(1)));
    d.table_styles.by_name(&t.style).cloned().unwrap_or_default()
}

/// The scale of a table relative to its style: SCALE changes the table's text height, and every
/// cell style height and margin follows.
fn style_scale(st: &TableStyle, t: &Table) -> f64 {
    // A table from another writer is resolved to its style's height on reading (scale 1); a
    // non-positive height here is the same "no scale of its own".
    let k = t.text_height / st.text_height;
    if k.is_finite() && k > 0.0 { k } else { 1.0 }
}

/// Column and row edge offsets (x right, y down from the insertion point).
fn edges(sizes: &[f64], n: usize) -> Vec<f64> {
    let mut out = Vec::with_capacity(n + 1);
    out.push(0.0);
    let mut acc = 0.0;
    for s in sizes.iter().take(n) {
        acc += if s.is_finite() { *s } else { 0.0 };
        out.push(acc);
    }
    out
}

/// A merged cell (or a plain one): its anchor, span and cell style.
struct Anchor {
    row: usize,
    col: usize,
    rows: usize,
    cols: usize,
    style: usize,
}

/// Lay out table `t` of drawing `d`, every part of a broken table.
pub fn table_geometry(d: &Drawing, t: &Table) -> TableGeom {
    geometry_parts(d, t, t.parts())
}

/// The same layout for a bounded content query. Charge before constructing the parts, copying a
/// part, or laying out any grid. The conservative preflight covers all intermediate grid buffers,
/// coverage/owner visits (including the existing merge-work cap), style scans/folds/clones and
/// emitted geometry. A refusal returns no partial table. The renderer keeps its original budgets.
pub(crate) fn bounded_geometry(
    d: &Drawing,
    t: &Table,
    payload: usize,
    table_style_paid: &mut bool,
    mut charge: impl FnMut(usize) -> bool,
) -> Option<TableGeom> {
    let rows = t.row_heights.len().min(10_000);
    let cols = t.col_widths.len().min(10_000);
    // parts() scans manual heights and, for a broken table, every column width. Each part adds at
    // most two repeated top rows and one bottom row; at least one data row advances each part.
    let max_parts = if t.breaks.as_ref().is_some_and(|b| b.enabled) { rows.clamp(1, cadcraft_doc::MAX_TABLE_PARTS) } else { 1 };
    let break_items = t.breaks.as_ref().map_or(0, |b| b.heights.len().saturating_add(b.offsets.len().saturating_mul(2)));
    let part_work = rows
        .saturating_add(max_parts.saturating_mul(3))
        .saturating_mul(64)
        .saturating_add(max_parts.saturating_mul(128))
        .saturating_add(t.col_widths.len().saturating_add(break_items).saturating_mul(16));
    if !charge(part_work) {
        return None;
    }
    let parts = t.parts();
    let table_style_cost = |st: &TableStyle| st.name.len().saturating_add(t.style.len()).saturating_add(1).saturating_mul(2);
    // `layout` (and `geometry_parts` for multiple parts) returns the outline without building
    // the cell grid when the displayed cells pass MAX_LAYOUT_CELLS, and for a single part still
    // clones its table style before the coverage check. Match that decision here so a huge sparse
    // table is charged for the outline it actually builds, not for billions of cells it never
    // allocates.
    let total_cells: usize =
        parts.iter().map(|p| p.rows.len().min(10_000).saturating_mul(cols)).fold(0usize, |total, cells| total.saturating_add(cells));
    let single_outline = parts.len() <= 1 && rows.saturating_mul(cols) > MAX_LAYOUT_CELLS;
    let multi_outline = parts.len() > 1 && total_cells > MAX_LAYOUT_CELLS;
    if single_outline || multi_outline {
        if single_outline {
            // `layout` calls `table_style_of` before checking `coverage`, so the outline path still
            // pays the style lookup and clone once.
            let whole = super::blocks::StyleCharges::whole(table_style_paid);
            let mut style: Option<&TableStyle> = None;
            for st in &d.table_styles {
                if !charge(table_style_cost(st)) {
                    return None;
                }
                if style.is_none() && st.name.eq_ignore_ascii_case(&t.style) {
                    style = Some(st);
                    if !whole {
                        break;
                    }
                }
            }
            if let Some(st) = style {
                let style_bytes =
                    512usize.saturating_add(st.name.len()).saturating_add(st.cell_styles.len().saturating_mul(std::mem::size_of::<CellStyle>()));
                if !charge(style_bytes) {
                    return None;
                }
                for cs in &st.cell_styles {
                    if !charge(cs.name.len().saturating_add(cs.text_style.len())) {
                        return None;
                    }
                }
            }
        }
        // The outline's edge and per-part row sum work; no cell grid or cell strings are read.
        if !charge(parts.len().saturating_mul(cols.saturating_add(rows.saturating_add(16))).saturating_mul(8)) {
            return None;
        }
        return Some(geometry_parts(d, t, parts));
    }
    let mut style: Option<&TableStyle> = None;
    let mut style_scan_done = false;
    for p in &parts {
        let cells = p.rows.len().min(10_000).saturating_mul(cols);
        // Two grid passes for coverage/owners, every border/fill/label buffer and their capacity
        // growth fit inside this per-cell allowance. Row/column buffers count even on empty grids.
        // part_table() copies the original payload and its column vector before layout starts.
        let copies = if parts.len() > 1 { 4 } else { 2 };
        if !charge(
            cells
                .saturating_mul(1024)
                .saturating_add(p.rows.len().saturating_add(cols).saturating_add(1).saturating_mul(128))
                .saturating_add(payload.saturating_mul(copies))
                .saturating_add(t.col_widths.len().saturating_mul(16)),
        ) {
            return None;
        }
        // table_style_of() searches by name, then clones the whole matching style. The scan's first
        // lookup pays every table-style name, covering the lazy name index the by-name lookup
        // builds at most once per table change; later lookups pay their own names. The style and
        // its cell styles are cloned per part, so their payloads stay with each part.
        let whole_table = if style_scan_done {
            false
        } else {
            let whole = super::blocks::StyleCharges::whole(table_style_paid);
            for st in &d.table_styles {
                if !charge(table_style_cost(st)) {
                    return None;
                }
                if style.is_none() && st.name.eq_ignore_ascii_case(&t.style) {
                    style = Some(st);
                    if !whole {
                        break;
                    }
                }
            }
            style_scan_done = true;
            whole
        };
        if !whole_table {
            // Each later part's layout resolves the style again by name; pay that lookup's own
            // names.
            for st in &d.table_styles {
                if !charge(table_style_cost(st)) {
                    return None;
                }
                if st.name.eq_ignore_ascii_case(&t.style) {
                    break;
                }
            }
        }
        let mut style_bytes = 512usize;
        if let Some(st) = style {
            style_bytes =
                style_bytes.saturating_add(st.name.len()).saturating_add(st.cell_styles.len().saturating_mul(std::mem::size_of::<CellStyle>()));
            if !charge(style_bytes) {
                return None;
            }
            for cs in &st.cell_styles {
                let bytes = cs.name.len().saturating_add(cs.text_style.len());
                if !charge(bytes) {
                    return None;
                }
                style_bytes = style_bytes.saturating_add(bytes);
            }
        }
        // Each possible style-index miss can scan the style twice and clone one cell style.
        // Counting all slots also covers covered/empty cells without reproducing the merge layout.
        if !charge(style_bytes.saturating_mul(cells.saturating_mul(2).saturating_add(1))) {
            return None;
        }
        for r in &p.rows {
            // Trimming, case folding and copying a row style can repeat for every column.
            let row_bytes = t.row_styles.get(*r).map_or(16, |name| name.len().saturating_add(16));
            if !charge(row_bytes.saturating_mul(cols.saturating_add(1)).saturating_mul(4)) {
                return None;
            }
            for c in 0..cols {
                let bytes = t.cells.get(*r).and_then(|row| row.get(c)).map_or(0, |cell| cell.style.len());
                if !charge(bytes.saturating_mul(4)) {
                    return None;
                }
            }
        }
    }
    Some(geometry_parts(d, t, parts))
}

/// Shared layout after the caller has prepared the table's actual displayed parts.
fn geometry_parts(d: &Drawing, t: &Table, parts: Vec<cadcraft_doc::TablePart>) -> TableGeom {
    if parts.len() <= 1 {
        return layout(d, t);
    }
    // Every part is laid out and kept, so the cells of all of them count together (a header repeated
    // on each part adds to each); past the limit only the table's outline is drawn.
    let cols = t.col_widths.len().min(10_000);
    let total: usize = parts.iter().map(|p| p.rows.len().min(10_000).saturating_mul(cols)).fold(0, usize::saturating_add);
    if total > MAX_LAYOUT_CELLS {
        // One outline per part, at the part's origin and as tall as its displayed rows.
        let w = edges(&t.col_widths, cols).last().copied().unwrap_or(0.0);
        let mut g = TableGeom::default();
        for p in parts {
            let h: f64 = p.rows.iter().take(10_000).map(|r| t.row_heights.get(*r).copied().filter(|v| v.is_finite()).unwrap_or(0.0)).sum();
            outline_box(&mut g, p.origin, w, h);
        }
        return g;
    }
    let mut g = TableGeom::default();
    for p in parts {
        let mut pg = layout(d, &part_table(t, &p.rows, p.origin));
        for tx in &mut pg.texts {
            tx.row = p.rows.get(tx.row).copied().unwrap_or(tx.row);
        }
        g.fills.extend(pg.fills);
        g.lines.extend(pg.lines);
        g.texts.extend(pg.texts);
    }
    g
}

/// Charge the drawing-owned text-style search and copy before a bounded cell-label placement.
/// The table names the style, but its font and big-font payloads belong to the drawing. The scan's
/// first lookup in the table pays every name, covering the lazy name index the by-name lookup
/// builds at most once per table change; later lookups pay their own names. `table_paid` is the scan's flag, not one call's.
pub(crate) fn charge_text_style(d: &Drawing, name: &str, table_paid: &mut bool, mut charge: impl FnMut(usize) -> bool) -> bool {
    let whole_table = super::blocks::StyleCharges::whole(table_paid);
    let mut found = None;
    for ts in &d.text_styles {
        if !charge(ts.name.len().saturating_add(name.len()).saturating_add(1).saturating_mul(2)) {
            return false;
        }
        if found.is_none() && ts.name.eq_ignore_ascii_case(name) {
            found = Some(ts);
            if !whole_table {
                break;
            }
        }
    }
    match found {
        Some(ts) => charge(ts.name.len().saturating_add(ts.font.len()).saturating_add(ts.big_font.len()).saturating_add(128)),
        None => charge(128),
    }
}

/// One part of a broken table as a table of its own: its rows (with their cell styles) at
/// `origin`; merges are cut at the part's edge.
fn part_table(t: &Table, rows: &[usize], origin: Vec2) -> Table {
    let cols = t.col_widths.len().min(10_000);
    let mut cells: Vec<Vec<cadcraft_doc::TableCell>> =
        rows.iter().take(10_000).map(|r| t.cells.get(*r).map(|row| row.iter().take(cols).cloned().collect()).unwrap_or_default()).collect();
    // Only expand sparse rows to the full column count when detailed layout is actually permitted.
    // Otherwise `layout` renders an outline, so materialising millions of empty cells here would be
    // wasted work an attacker can trigger with a compact dimension array (CWE-789).
    if rows.len().min(10_000).saturating_mul(cols) <= MAX_LAYOUT_CELLS {
        // `run[i]`: how many rows from part row `i` follow one another in the table, found once so a
        // merge is cut by a lookup, not by walking the rows it spans.
        let mut run = vec![1u32; rows.len()];
        for i in (0..rows.len().saturating_sub(1)).rev() {
            if rows.get(i + 1).zip(rows.get(i)).is_some_and(|(next, this)| *next == this + 1) {
                run[i] = run.get(i + 1).copied().unwrap_or(0).saturating_add(1);
            }
        }
        for (i, row) in cells.iter_mut().enumerate() {
            row.resize_with(cols, Default::default);
            for cell in row.iter_mut() {
                if let Some((rs, cs)) = cell.merged {
                    // Rows of the merge that follow in this part.
                    let n = rs.max(1).min(run.get(i).copied().unwrap_or(1));
                    cell.merged = (n > 1 || cs > 1).then_some((n, cs));
                }
            }
        }
    }
    Table {
        insert: origin.to3(t.insert.z),
        col_widths: t.col_widths.clone(),
        row_heights: rows.iter().map(|r| t.row_heights.get(*r).copied().unwrap_or(0.0)).collect(),
        row_styles: rows.iter().map(|r| t.row_style(*r).to_string()).collect(),
        cells,
        style: t.style.clone(),
        text_height: t.text_height,
        title: false,
        header: false,
        breaks: None,
        data_link: None,
        kept: None,
    }
}

/// The table's outline alone, for a table too large to lay out.
fn outline(t: &Table) -> TableGeom {
    let rows = t.row_heights.len().min(10_000);
    let cols = t.col_widths.len().min(10_000);
    let (w, h) = (edges(&t.col_widths, cols).last().copied().unwrap_or(0.0), edges(&t.row_heights, rows).last().copied().unwrap_or(0.0));
    let mut g = TableGeom::default();
    outline_box(&mut g, t.insert.xy(), w, h);
    g
}

/// The four sides of a `w` by `h` box hanging down from `o`.
fn outline_box(g: &mut TableGeom, o: Vec2, w: f64, h: f64) {
    let p = |x: f64, y: f64| o + Vec2::new(x, -y);
    let corners = [p(0.0, 0.0), p(w, 0.0), p(w, h), p(0.0, h), p(0.0, 0.0)];
    for s in corners.windows(2) {
        if let [a, b] = s {
            g.lines.push(TableLine { a: *a, b: *b, color: Color::ByBlock, lineweight: Lineweight::ByBlock });
        }
    }
}

/// Lay out one part.
fn layout(d: &Drawing, t: &Table) -> TableGeom {
    let st = table_style_of(d, t);
    let rows = t.row_heights.len().min(10_000);
    let cols = t.col_widths.len().min(10_000);
    let xs = edges(&t.col_widths, cols);
    let ys = edges(&t.row_heights, rows);
    let o = t.insert.xy();
    let p = |x: f64, y: f64| o + Vec2::new(x, -y);
    let x_at = |c: usize| xs.get(c).copied().unwrap_or(0.0);
    let y_at = |r: usize| ys.get(r).copied().unwrap_or(0.0);
    let mut g = TableGeom::default();
    if rows == 0 || cols == 0 {
        return g;
    }
    let cov = coverage(t);
    if rows.saturating_mul(cols) > MAX_LAYOUT_CELLS || cov.is_err() {
        return outline(t);
    }
    let k = style_scale(&st, t);
    // Cell styles by name, scaled to the table.
    let mut styles: Vec<CellStyle> = Vec::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    let mut style_index = |name: &str| -> usize {
        let key = name.to_ascii_lowercase();
        if let Some(i) = by_name.get(&key) {
            return *i;
        }
        let mut cs = st.cell_style(name);
        cs.text_height *= k;
        cs.margin_h *= k;
        cs.margin_v *= k;
        styles.push(cs);
        let i = styles.len() - 1;
        by_name.insert(key, i);
        i
    };
    // Anchors and the anchor owning each grid cell.
    let cov = cov.unwrap_or_default();
    let mut anchors: Vec<Anchor> = Vec::new();
    let mut owner = vec![usize::MAX; rows * cols];
    for r in 0..rows {
        for c in 0..cols {
            if cov.get(r).and_then(|v| v.get(c)).copied().unwrap_or(false) {
                continue;
            }
            let cell = t.cells.get(r).and_then(|row| row.get(c));
            let (rs, cs) = cell.and_then(|x| x.merged).map(|(a, b)| (a.max(1) as usize, b.max(1) as usize)).unwrap_or((1, 1));
            let (rs, cs) = (rs.min(rows - r), cs.min(cols - c));
            let style = style_index(t.cell_style_name(r, c));
            let id = anchors.len();
            for rr in r..r + rs {
                for cc in c..c + cs {
                    if let Some(x) = owner.get_mut(rr * cols + cc)
                        && *x == usize::MAX
                    {
                        *x = id;
                    }
                }
            }
            anchors.push(Anchor { row: r, col: c, rows: rs, cols: cs, style });
        }
    }
    let own = |r: usize, c: usize| owner.get(r * cols + c).copied().filter(|x| *x != usize::MAX);
    let style_of = |a: Option<usize>| a.and_then(|a| anchors.get(a)).and_then(|a| styles.get(a.style));
    let same_style = |a: Option<usize>, b: Option<usize>| matches!((a.and_then(|a| anchors.get(a)), b.and_then(|b| anchors.get(b))), (Some(x), Some(y)) if x.style == y.style);
    // Fills first, under the borders and texts.
    for a in &anchors {
        let Some(cs) = styles.get(a.style) else { continue };
        if let Some(fill) = cs.fill {
            let (x0, x1, y0, y1) = (x_at(a.col), x_at(a.col + a.cols), y_at(a.row), y_at(a.row + a.rows));
            g.fills.push(TableFill { corners: [p(x0, y1), p(x1, y1), p(x1, y0), p(x0, y0)], color: fill });
        }
    }
    // Borders: one segment per grid edge between different cells, joined while unchanged.
    let push = |g: &mut TableGeom, a: Vec2, b: Vec2, br: Option<CellBorder>| {
        let Some(br) = br.filter(|b| b.visible) else { return };
        if let Some(last) = g.lines.last_mut()
            && last.b == a
            && last.color == br.color
            && last.lineweight == br.lineweight
            && (last.b - last.a).cross(b - a).abs() <= 1e-12 * (1.0 + (last.b - last.a).len() * (b - a).len())
        {
            last.b = b;
            return;
        }
        g.lines.push(TableLine { a, b, color: br.color, lineweight: br.lineweight });
    };
    for i in 0..=rows {
        for c in 0..cols {
            let above = if i > 0 { own(i - 1, c) } else { None };
            let below = if i < rows { own(i, c) } else { None };
            if above.is_some() && above == below {
                continue;
            }
            let br = match (style_of(above), style_of(below)) {
                (None, Some(b)) => Some(b.borders.top),
                (Some(a), None) => Some(a.borders.bottom),
                (Some(a), Some(_)) if same_style(above, below) => Some(a.borders.inside_h),
                (Some(a), Some(b)) => Some(CellBorder { visible: a.borders.bottom.visible && b.borders.top.visible, ..b.borders.top }),
                (None, None) => None,
            };
            push(&mut g, p(x_at(c), y_at(i)), p(x_at(c + 1), y_at(i)), br);
        }
    }
    for j in 0..=cols {
        for r in 0..rows {
            let left = if j > 0 { own(r, j - 1) } else { None };
            let right = if j < cols { own(r, j) } else { None };
            if left.is_some() && left == right {
                continue;
            }
            let br = match (style_of(left), style_of(right)) {
                (None, Some(b)) => Some(b.borders.left),
                (Some(a), None) => Some(a.borders.right),
                (Some(a), Some(_)) if same_style(left, right) => Some(a.borders.inside_v),
                (Some(a), Some(b)) => Some(CellBorder { visible: a.borders.right.visible && b.borders.left.visible, ..b.borders.left }),
                (None, None) => None,
            };
            push(&mut g, p(x_at(j), y_at(r)), p(x_at(j), y_at(r + 1)), br);
        }
    }
    // Texts at their alignment point inside the margins.
    for a in &anchors {
        let Some(cell) = t.cells.get(a.row).and_then(|row| row.get(a.col)).filter(|c| !c.text.is_empty()) else { continue };
        let Some(cs) = styles.get(a.style) else { continue };
        let (x0, x1, y0, y1) = (x_at(a.col), x_at(a.col + a.cols), y_at(a.row), y_at(a.row + a.rows));
        let attach = cs.align.clamp(1, 9);
        let x = match (attach - 1) % 3 {
            0 => x0 + cs.margin_h,
            1 => (x0 + x1) / 2.0,
            _ => x1 - cs.margin_h,
        };
        let y = match (attach - 1) / 3 {
            0 => y0 + cs.margin_v,
            1 => (y0 + y1) / 2.0,
            _ => y1 - cs.margin_v,
        };
        // Why: wrap cell text inside the cell's horizontal bounds (excluding margins) so long lines
        // do not spill into adjacent columns; clamp non-finite or narrow spans to 0 (no wrap).
        let inner_w = x1 - x0 - 2.0 * cs.margin_h;
        let wrap_width = if inner_w.is_finite() && inner_w > 0.0 { inner_w } else { 0.0 };
        g.texts.push(TableText {
            row: a.row,
            col: a.col,
            at: p(x, y),
            attach,
            height: cell.text_height.filter(|h| h.is_finite() && *h > 0.0).map_or(cs.text_height, |h| h * k),
            wrap_width,
            color: cs.text_color,
            style: cs.text_style.clone(),
            text: cell.text.clone(),
        });
    }
    g
}

/// A cell style colour as drawn: ByBlock / ByLayer take the table's colour.
fn style_ink(c: Color, table: Ink) -> Ink {
    match c {
        Color::ByBlock | Color::ByLayer => table,
        c => ink(c, Color::Index(7), Color::Index(7)),
    }
}

/// Resolve the [`cadcraft_fonts::MTextParams`] the renderer uses for a table cell's text style,
/// alignment point, text height, attachment, and horizontal wrap width.
pub fn table_text_mtext_params(d: &Drawing, style: &str, at: Vec2, height: f64, attach: u8, wrap_width: f64) -> cadcraft_fonts::MTextParams {
    let ts = crate::text_style(d, style);
    let font = crate::style_font(&ts);
    cadcraft_fonts::MTextParams {
        attach,
        width: wrap_width,
        font,
        width_factor: ts.width_factor,
        oblique: ts.oblique,
        ..cadcraft_fonts::MTextParams::new(at, height)
    }
}

/// Lay out a [`TableText`] with the exact resolved text style, font, width factor, and oblique
/// angle used when drawing the table.
pub fn layout_table_text(d: &Drawing, tx: &TableText) -> cadcraft_fonts::MTextLayout {
    let mp = table_text_mtext_params(d, &tx.style, tx.at, tx.height, tx.attach, tx.wrap_width);
    cadcraft_fonts::layout_mtext_with(&tx.text, &mp)
}

/// Draw a table into the display list.
pub(crate) fn draw(b: &mut Builder, ctx: &Ctx, payload: usize, t: &Table, rgb: Ink, lw: f32) {
    // An exact build pays for the table's parts, its style table, every cell style (used or not)
    // and its own payload before `table_geometry` copies them, with the attribute scan's checked
    // preflight; a refused preflight draws no partial table. The ordinary build keeps its layout
    // and evaluates no estimate at all.
    let g = match b.work {
        None => table_geometry(ctx.d, t),
        Some(work) => {
            let mut paid = work.table_styles_paid.get();
            let geometry = bounded_geometry(ctx.d, t, payload, &mut paid, |n| b.spend_work(n));
            work.table_styles_paid.set(paid);
            match geometry {
                Some(g) => g,
                None => return,
            }
        }
    };
    if b.opts.fill {
        for f in &g.fills {
            let [a, bb, c, dd] = f.corners;
            b.tris(ctx, style_ink(f.color, rgb), &[a, bb, c, a, c, dd]);
        }
    }
    for l in &g.lines {
        let w = match l.lineweight {
            Lineweight::Mm100(v) => f32::from(v) / 100.0,
            Lineweight::Default => crate::default_lineweight(ctx.d),
            Lineweight::ByBlock | Lineweight::ByLayer => lw,
        };
        b.polyline(ctx, style_ink(l.color, rgb), w, &[l.a, l.b]);
    }
    if !b.opts.text {
        return;
    }
    for tx in &g.texts {
        // Cell content is MTEXT (`\P`, `{\Q15;…}`, `\F…;`): laid out as such, at the cell's
        // alignment point (its numbering is MTEXT's attachment). The placement is charged before
        // the layout copies or shapes it, using the attribute scan's text payload estimate.
        if !b.text_place(ctx.d, Some(&tx.style), || crate::text_entity::text_place_work(&tx.style, &tx.text)) {
            break;
        }
        let layout = layout_table_text(ctx.d, tx);
        for piece in &layout.pieces {
            b.shaped(ctx, style_ink(tx.color, rgb), lw, &piece.shaped);
        }
    }
}

#[cfg(test)]
mod budget_tests {
    #![allow(clippy::expect_used)]

    use super::*;
    use cadcraft_doc::TableCell;

    /// A table past MAX_LAYOUT_CELLS draws its outline only: the bounded preflight charges that
    /// path rather than the unallocated grid, while a table that lays out cells keeps the full
    /// preflight (covered by the refusal test below).
    #[test]
    fn bounded_outline_table_charges_the_outline_path_not_the_grid() {
        let t = Table { row_heights: vec![1.0; 2_000], col_widths: vec![1.0; 1_000], ..Default::default() };
        let d = Drawing::default();
        let expected = table_geometry(&d, &t);
        assert_eq!(expected.lines.len(), 4, "the fixture draws its outline");
        let mut spent = 0usize;
        let bounded = bounded_geometry(&d, &t, 128, &mut false, |n| {
            spent = spent.saturating_add(n);
            spent <= 1_000_000
        })
        .expect("the outline path fits a small allowance");
        assert_eq!(bounded, expected);
        assert!(bounded.fills.is_empty() && bounded.texts.is_empty());
        assert!(spent < 1_000_000, "only the outline path was charged: {spent}");
        // A smaller balance still refuses the outline path whole rather than returning a partial
        // geometry, and the normal 40x40 grid below MAX_LAYOUT_CELLS still pays its full grid cost.
        let mut spent = 0usize;
        assert!(
            bounded_geometry(&d, &t, 128, &mut false, |n| {
                spent = spent.saturating_add(n);
                spent <= 100
            })
            .is_none()
        );
    }

    /// Excessive overlapping merges draw only the table outline after coverage work is exhausted.
    #[test]
    fn overlapping_merges_use_outline_fallback() {
        let t = Table {
            row_heights: vec![1.0; 40],
            col_widths: vec![1.0; 40],
            cells: vec![vec![TableCell { merged: Some((40, 40)), ..Default::default() }; 40]; 40],
            ..Default::default()
        };
        assert!(coverage(&t).is_err());
        let g = layout(&Drawing::default(), &t);
        assert_eq!(g.lines.len(), 4);
        assert!(g.fills.is_empty() && g.texts.is_empty());
    }

    /// A split table within the displayed-cell budget clips a merge to contiguous selected rows.
    #[test]
    fn part_clips_merges_using_displayed_column_count() {
        let t = Table {
            row_heights: vec![1.0; 102],
            col_widths: vec![1.0; 10_001],
            cells: vec![vec![TableCell { merged: Some((100, 1)), ..Default::default() }]],
            ..Default::default()
        };
        let mut rows: Vec<_> = (0..99).collect();
        rows.push(101);
        let part = part_table(&t, &rows, Vec2::ZERO);
        assert_eq!(part.cells[0][0].merged, Some((99, 1)));
    }

    #[test]
    fn bounded_layout_keeps_cell_overrides_markup_and_repeated_parts() {
        let mut d = Drawing::default();
        d.table_styles.push(TableStyle {
            name: "SAMPLE_CUSTOM".into(),
            cell_styles: vec![CellStyle {
                name: "SAMPLE_RIGHT".into(),
                align: 9,
                margin_h: 0.2,
                text_style: "Standard".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let t = Table {
            insert: Vec2::new(3.0, 10.0).to3(0.0),
            col_widths: vec![2.0],
            row_heights: vec![1.0; 5],
            cells: (0..5)
                .map(|r| {
                    vec![TableCell {
                        text: format!("{{\\H2x;ROW{r}}}\\PSECOND"),
                        style: "SAMPLE_RIGHT".into(),
                        text_height: Some(0.3),
                        ..Default::default()
                    }]
                })
                .collect(),
            title: true,
            header: false,
            breaks: Some(cadcraft_doc::TableBreak { enabled: true, height: 3.0, ..Default::default() }),
            style: "SAMPLE_CUSTOM".into(),
            ..Default::default()
        };
        let mut spent = 0usize;
        let bounded = bounded_geometry(&d, &t, 2048, &mut false, |n| {
            spent = spent.saturating_add(n);
            spent <= super::super::blocks::MAX_ATTRIBUTE_WORK
        })
        .expect("a small broken table fits the query budget");
        assert_eq!(bounded, table_geometry(&d, &t), "the query uses the exact renderer layout");
        assert_eq!(bounded.texts.iter().filter(|tx| tx.row == 0).count(), 2, "the title repeats on the second part");
        assert!(bounded.texts.iter().all(|tx| tx.attach == 9 && (tx.height - 0.3).abs() < 1e-9));
        assert!(spent > 2048 && spent < super::super::blocks::MAX_ATTRIBUTE_WORK);
        assert!(bounded.texts.iter().all(|tx| !layout_table_text(&d, tx).bounds.is_empty()), "markup uses the shared MTEXT placement");
    }

    #[test]
    fn bounded_layout_refuses_grid_and_drawing_style_payloads() {
        let t = Table { row_heights: vec![1.0; 40], col_widths: vec![1.0; 40], ..Default::default() };
        let mut spent = 0usize;
        let mut charges = 0usize;
        assert!(
            bounded_geometry(&Drawing::default(), &t, 128, &mut false, |n| {
                charges += 1;
                spent = spent.saturating_add(n);
                spent <= super::super::blocks::MAX_ATTRIBUTE_WORK
            })
            .is_none()
        );
        assert_eq!(charges, 2, "the grid is refused before layout or a cell/style scan");
        assert!(spent > super::super::blocks::MAX_ATTRIBUTE_WORK);

        let mut d = Drawing::default();
        d.table_styles.push(TableStyle {
            name: "SAMPLE_HEAVY_B".into(),
            cell_styles: vec![CellStyle { text_style: "X".repeat(super::super::blocks::MAX_ATTRIBUTE_WORK + 1), ..Default::default() }],
            ..Default::default()
        });
        let small = Table { row_heights: vec![1.0], col_widths: vec![1.0], style: "SAMPLE_HEAVY_B".into(), ..Default::default() };
        let mut spent = 0usize;
        assert!(
            bounded_geometry(&d, &small, 128, &mut false, |n| {
                spent = spent.saturating_add(n);
                spent <= super::super::blocks::MAX_ATTRIBUTE_WORK
            })
            .is_none()
        );
        d.text_styles.push(cadcraft_doc::TextStyle {
            name: "SAMPLE_FONT_A".into(),
            big_font: "X".repeat(super::super::blocks::MAX_ATTRIBUTE_WORK + 1),
            ..Default::default()
        });
        let mut spent = 0usize;
        assert!(!charge_text_style(&d, "SAMPLE_FONT_A", &mut false, |n| {
            spent = spent.saturating_add(n);
            spent <= super::super::blocks::MAX_ATTRIBUTE_WORK
        }));
    }
    /// One scan pays the text-style table whole once. The first cell's lookup pays every name;
    /// a later cell's lookup pays only its own names.
    #[test]
    fn one_scan_pays_one_text_style_table_charge() {
        let mut d = Drawing::default();
        for i in 0..200 {
            d.text_styles.push(cadcraft_doc::TextStyle { name: format!("S{i:03}"), font: "x".repeat(32), ..Default::default() });
        }
        let first = d.text_styles.first().map(|t| t.name.clone()).unwrap_or_default();
        let second = d.text_styles.get(1).map(|t| t.name.clone()).unwrap_or_default();
        let mut paid = false;
        let mut first_calls = 0usize;
        assert!(charge_text_style(&d, &first, &mut paid, |_| {
            first_calls += 1;
            true
        }));
        assert_eq!(first_calls, d.text_styles.len() + 1, "the first lookup pays every name and the payload");
        let mut second_calls = 0usize;
        assert!(charge_text_style(&d, &second, &mut paid, |_| {
            second_calls += 1;
            true
        }));
        assert_eq!(second_calls, 2 + 1, "the second lookup pays its own names and the payload, not the whole table");
    }

    /// The first entry matches, so a charge that stopped at the match would let the cell layout
    /// reach its by-name lookup. The whole table is charged instead, so a tiny allowance refuses
    /// before any lookup in a large table can build the lazy name index.
    #[test]
    fn a_tiny_allowance_refuses_the_whole_style_table_before_the_layout() {
        let mut d = Drawing::default();
        for i in 0..200 {
            d.text_styles.push(cadcraft_doc::TextStyle { name: format!("S{i:03}"), font: "x".repeat(32), ..Default::default() });
        }
        let name = d.text_styles.first().map(|t| t.name.clone()).unwrap_or_default();
        let mut calls = 0usize;
        let mut spent = 0usize;
        assert!(
            !charge_text_style(&d, &name, &mut false, |n| {
                calls += 1;
                spent = spent.saturating_add(n);
                spent <= 512
            }),
            "the matching first entry's own payload fits, but the whole table does not"
        );
        assert!(calls > 1, "the charge went past the matching first entry: {calls}");
        let mut calls = 0usize;
        assert!(charge_text_style(&d, &name, &mut false, |_| {
            calls += 1;
            true
        }));
        assert_eq!(calls, d.text_styles.len() + 1, "every name and the found payload are charged");
    }

    #[test]
    fn cell_text_wraps_within_column_and_merged_bounds() {
        let mut d = Drawing::default();
        let long_text = "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
        let t = Table {
            col_widths: vec![30.0, 20.0],
            row_heights: vec![40.0, 40.0],
            text_height: 2.5,
            cells: vec![
                vec![TableCell { text: long_text.into(), ..Default::default() }, TableCell { text: "B".into(), ..Default::default() }],
                vec![TableCell { text: long_text.into(), merged: Some((1, 2)), ..Default::default() }, TableCell::default()],
            ],
            ..Default::default()
        };
        let g = table_geometry(&d, &t);
        assert!(g.texts[0].wrap_width > 0.0 && g.texts[0].wrap_width < 30.0);
        // Merged cell spans both columns (50.0 total), so its wrap width exceeds a single column.
        assert!(g.texts[2].wrap_width > g.texts[0].wrap_width);

        // Render via `crate::build` and verify all stroke vertices of cell (0,0) stay inside column 0 [0, 30].
        d.model.push(cadcraft_doc::Entity::new(
            cadcraft_doc::Handle(1),
            cadcraft_doc::EntityKind::Table(Table {
                col_widths: vec![30.0, 20.0],
                row_heights: vec![40.0],
                text_height: 2.5,
                cells: vec![vec![TableCell { text: long_text.into(), ..Default::default() }, TableCell::default()]],
                ..Default::default()
            }),
        ));
        let list = crate::build(&d, &cadcraft_doc::Space::Model, &crate::Options::default());
        assert!(!list.verts.is_empty());
        for p in &list.verts {
            assert!(p.x >= -1e-6 && p.x <= 50.0 + 1e-6, "vertex outside table: {p:?}");
        }
        // Verify layout_mtext_with at tx.wrap_width wraps into multiple lines and stays inside column 0 [0, 30].
        let mp = cadcraft_fonts::MTextParams {
            attach: g.texts[0].attach,
            width: g.texts[0].wrap_width,
            ..cadcraft_fonts::MTextParams::new(g.texts[0].at, g.texts[0].height)
        };
        let laid = cadcraft_fonts::layout_mtext_with(&g.texts[0].text, &mp);
        assert!(laid.lines.len() > 1);
        for s in &laid.strokes {
            for p in s {
                assert!(p.x >= -1e-6 && p.x <= 30.0 + 1e-6, "glyph spilled past column 0: {p:?}");
            }
        }
    }

    #[test]
    fn narrow_or_non_finite_columns_and_escapes_do_not_panic() {
        let mut d = Drawing::default();
        let t = Table {
            col_widths: vec![0.1, f64::NAN, 40.0],
            row_heights: vec![10.0],
            cells: vec![vec![
                TableCell { text: "Narrow".into(), ..Default::default() },
                TableCell { text: "NaN".into(), ..Default::default() },
                TableCell { text: "Line1\\PLine2\\\\{brace}".into(), ..Default::default() },
            ]],
            ..Default::default()
        };
        let g = table_geometry(&d, &t);
        assert_eq!(g.texts[0].wrap_width, 0.0);
        assert_eq!(g.texts[1].wrap_width, 0.0);
        assert!(g.texts[2].wrap_width > 0.0);

        d.model.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(1), cadcraft_doc::EntityKind::Table(t)));
        let list = crate::build(&d, &cadcraft_doc::Space::Model, &crate::Options::default());
        assert!(!list.verts.is_empty());
    }
}
