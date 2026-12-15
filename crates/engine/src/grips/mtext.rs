//! MTEXT frame grips: the insertion point, the width of the first column and, when the text has
//! columns, the height of the first column. The frame comes from the renderer's own layout, so
//! the grips follow wrapped text, every attachment point and the rotation.

use cadcraft_doc::{Drawing, EntityKind, MText, MTextColumnType, MTextColumns};
use cadcraft_geom::{EPS, Vec2, Vec3};

use super::{set_xy, stretch_grip};

/// Index of the width grip.
const WIDTH: usize = 1;
/// Index of the column-height grip (only text with columns has it).
const COLUMN_HEIGHT: usize = 2;

/// The frame of an MTEXT, in world coordinates.
struct Frame {
    /// Top-left corner of the whole box (all columns): what resizing keeps in place.
    anchor: Vec2,
    /// Top-left corner of the first column in the text's own flow (it is not the box's when the
    /// columns run right to left).
    column: Vec2,
    /// Width of the first column.
    width: f64,
    /// Height of the first column.
    height: f64,
    /// Columns the text flows through, as laid out.
    columns: usize,
}

fn frame(d: &Drawing, t: &MText) -> Option<Frame> {
    let line = d.mtext_height(t);
    if !t.insert.xy().is_finite() || !t.rotation.is_finite() || !t.width.is_finite() || !line.is_finite() || line <= EPS {
        return None;
    }
    let mut local = t.clone();
    local.insert = Vec3::ZERO;
    local.rotation = 0.0;
    let layout = cadcraft_render::layout_mtext_entity(d, &local);
    let first = layout.column_bounds.first().copied().unwrap_or(layout.bounds);
    if first.is_empty() || layout.bounds.is_empty() {
        return None;
    }
    let to_world = |p: Vec2| t.insert.xy() + p.rotate(t.rotation);
    let anchor = to_world(Vec2::new(layout.bounds.min.x, layout.bounds.max.y));
    let column = to_world(Vec2::new(first.min.x, first.max.y));
    // Width 0 means no wrapping: the frame is as wide as the text.
    let width = if t.width > EPS { t.width } else { first.width() };
    let ok = anchor.is_finite() && column.is_finite() && width.is_finite() && width > EPS && first.height().is_finite();
    ok.then_some(Frame { anchor, column, width, height: first.height(), columns: layout.column_bounds.len().max(1) })
}

/// The grips of an MTEXT as drawn: insertion, width and, with columns, column height.
///
/// A shape grip that would sit on the insertion point moves along its own edge, so every grip
/// stays pickable. That happens to the width grip of plain text and of one column at attachment 3
/// (the insertion point is the top-right corner), to the width grip of two columns without a
/// gutter at attachment 2 (top middle), and to the height grip of one column at attachment 8
/// (bottom middle).
pub(super) fn grips(d: &Drawing, t: &MText) -> Option<Vec<Vec2>> {
    let f = frame(d, t)?;
    let at = |x: f64, y: f64| f.column + Vec2::new(x, y).rotate(t.rotation);
    let insert = t.insert.xy();
    let clear = |p: Vec2, other: Vec2| if p.near(insert, 1e-9 * (1.0 + insert.len())) { other } else { p };
    let mut out = vec![insert, clear(at(f.width, 0.0), at(f.width, -f.height / 2.0))];
    if t.columns.is_some() {
        out.push(clear(at(f.width / 2.0, -f.height), at(f.width / 4.0, -f.height)));
    }
    out.iter().all(|p| p.is_finite()).then_some(out)
}

/// Stretch grip `index` of `t` to `to`. The width grip sets the column width and the height grip
/// the height of the first column; character size never changes. A width or height that would
/// be zero or negative is refused, as the radius of a circle is. The box's top-left corner stays
/// where it was whatever the attachment point and column flow.
pub(super) fn stretch(d: &Drawing, t: &MText, index: usize, to: Vec2) -> Option<EntityKind> {
    if index == 0 {
        return stretch_grip(&EntityKind::MText(t.clone()), 0, to);
    }
    if !to.is_finite() || (index == COLUMN_HEIGHT && t.columns.is_none()) {
        return None;
    }
    let f = frame(d, t)?;
    let local = (to - f.column).rotate(-t.rotation);
    let mut n = t.clone();
    match index {
        WIDTH => {
            // With columns running right to left the first column is the rightmost: the grip is
            // at the box's right edge, which is n widths and n - 1 gutters from the anchor, and
            // the first column's own left edge moves when the width changes.
            let w = match &t.columns {
                Some(c) if c.flow_reversed => reversed_width(d, t, &f, c, to)?,
                _ => local.x,
            };
            if !(w.is_finite() && w > EPS) {
                return None;
            }
            n.width = w;
        }
        COLUMN_HEIGHT if local.y.is_finite() && -local.y > EPS => {
            let height = -local.y;
            let c = n.columns.as_mut()?;
            match (c.kind, c.auto_height) {
                // Manual dynamic heights: the grip is on the first column. The last height
                // repeats for the columns after the list, so a one-entry list would give every
                // column the new height: keep the old height for the columns after the first.
                (MTextColumnType::Dynamic, false) => match c.heights.len() {
                    0 => c.heights = vec![height, c.height],
                    1 => c.heights = vec![height, c.heights[0]],
                    _ => c.heights[0] = height,
                },
                _ => c.height = height,
            }
            if n.width <= EPS {
                n.width = f.width;
            }
        }
        _ => return None,
    }
    let new = frame(d, &n)?;
    // A column the text cannot fit in (a taller line than the height asked for, say a \\H3x; size
    // change) is drawn taller: refuse the height, which the grip could not reach.
    if index == COLUMN_HEIGHT && new.height > -local.y + 1e-9 * (1.0 + local.y.abs()) {
        return None;
    }
    let new_anchor = new.anchor;
    let insert = t.insert.xy() + f.anchor - new_anchor;
    if !insert.is_finite() {
        return None;
    }
    set_xy(&mut n.insert, insert);
    Some(EntityKind::MText(n))
}

/// Most layouts [`reversed_width`] runs for one grip move.
const SOLVE_LAYOUTS: usize = 32;

/// The column width that puts the right edge of a right-to-left box at `to`, or `None`.
///
/// For `k` columns the right edge is `k` widths and `k - 1` gutters from the box's anchor, so
/// the width for `k` columns is `w(k) = (x - (k - 1) * gutter) / k`. The number of columns the
/// layout really gives at that width, `h(k)`, is the layout's own answer (static columns always
/// have their stored count; dynamic ones as many as the text needs, up to a thousand), so a
/// width is a solution exactly when `h(k) == k`. Starting at one column, `k` is replaced by
/// `h(k)` until that holds. If the counts cycle (formatted line heights can make the count fall
/// as the width falls) a count not tried yet is taken, the box's current count first, then the
/// smallest. Counts are tried at most once each.
///
/// What this guarantees: a returned width was checked by laying the text out at it, and gives
/// exactly `k` columns whose right edge is `to`. What it does not: when no width is found within
/// [`SOLVE_LAYOUTS`] layouts (the column count does not settle, or the target is too narrow for
/// the columns it needs) the answer is `None` and the edit is refused, not approximated. It is not shown that a
/// solution is found whenever one exists. The cost
/// is at most [`SOLVE_LAYOUTS`] layouts per grip move, usually two or three.
fn reversed_width(d: &Drawing, t: &MText, f: &Frame, c: &MTextColumns, to: Vec2) -> Option<f64> {
    let x = (to - f.anchor).rotate(-t.rotation).x;
    let gutter = c.gutter.max(0.0);
    let mut k = 1usize;
    let mut tried: Vec<usize> = Vec::with_capacity(SOLVE_LAYOUTS);
    for _ in 0..SOLVE_LAYOUTS {
        tried.push(k);
        let w = (x - (k as f64 - 1.0) * gutter) / k as f64;
        if !(w.is_finite() && w > EPS) {
            // Too narrow for k columns, and so for every larger count: only a smaller count
            // not tried yet can still work.
            k = (1..).find(|c| !tried.contains(c)).filter(|c| *c < k)?;
            continue;
        }
        let mut n = t.clone();
        n.width = w;
        let got = frame(d, &n)?.columns;
        if got == k {
            return Some(w);
        }
        // Formatted line heights can make the count fall as the width falls, so the iteration
        // may cycle: then try a count not tried yet, the box's current one first.
        k = if tried.contains(&got) {
            let unseen = |c: &usize| !tried.contains(c);
            std::iter::once(f.columns).filter(unseen).chain(1..).find(unseen)?
        } else {
            got
        };
    }
    None
}
