use super::{Bounds2, Builder, Color, Ctx, Drawing, Ink, Rgb, Vec2, ink};

/// The text style of an entity (Standard defaults when missing).
pub(crate) fn text_style(d: &Drawing, name: &str) -> cadcraft_doc::TextStyle {
    d.text_style(name).cloned().unwrap_or_default()
}

/// Charge the drawing-owned text-style search, its strings and the copy a placement makes of them,
/// **before** any of it runs: the search itself walks the drawing's style table, so a value with a
/// short style name can still make a caller read (and then copy) a huge drawing-owned payload. A
/// style the drawing does not have draws with the default and copies no drawing-owned strings.
///
/// The scan's first lookup in the table pays every name, covering the lazy name index the
/// by-name lookup builds at most once per table change; later lookups pay their own names.
/// `table_paid` is the scan's flag, not one call's.
///
/// This is [`super::table::charge_text_style`]'s shape. `charge` must not allocate.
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

/// The font a text style draws with: its font file (TrueType, or an SHX font found by name),
/// its big font and its vertical flag.
pub fn style_font(ts: &cadcraft_doc::TextStyle) -> cadcraft_fonts::TextFont {
    cadcraft_fonts::TextFont::resolve_style(&ts.font, &ts.big_font, ts.vertical)
}

/// The work one TEXT / ATTRIB / ATTDEF placement charges an exact-selection build before the
/// value is shaped, in the bounded attribute scan's units: its style name, the value's bytes, the
/// shaped characters and a flat placement. Shared so the two account for a label the same way.
pub(crate) fn text_place_work(style: &str, value: &str) -> usize {
    style.len().saturating_add(value.len()).saturating_add(crate::blocks::shape_work(value)).saturating_add(96)
}

/// Shape a TEXT / ATTRIB / ATTDEF with its style's font and generation flags, at the height it is
/// drawn at ([`Drawing::text_height`]: a text stored without a height takes its style's or the
/// drawing's text size).
pub fn place_text_entity(d: &Drawing, t: &cadcraft_doc::Text, value: &str) -> (cadcraft_fonts::Shaped, Bounds2) {
    let (font, mut params) = text_params(d, t, t.rotation);
    params.height = d.text_height(t);
    cadcraft_fonts::place(&font, value, &params)
}

/// The dimensions used to display a two-point TEXT, ATTRIB or ATTDEF, for file writers.
pub fn fitted_text_entity(d: &Drawing, t: &cadcraft_doc::Text, value: &str) -> cadcraft_doc::Text {
    let (font, params) = text_params(d, t, t.rotation);
    let fitted = cadcraft_fonts::fit_params(&font, value, &params);
    cadcraft_doc::Text { height: fitted.height, rotation: fitted.rotation, width_factor: fitted.width_factor, ..t.clone() }
}

/// The oriented corners of the box the build draws `value` in for `t`: the renderer's own
/// placement, so an Aligned or Fit value spans its two points and its justification, mirroring and
/// width factor are the ones the glyphs take. `rotation` is the rotation the text draws at — the
/// caller passes 0 where the build draws text that matches the layout's orientation upright
/// ([`cadcraft_doc::Common::matches_layout_orientation`]). The corners stay in the text's own
/// orientation so a container transform can be applied before the single axis-aligned reduction.
pub fn text_rect(d: &Drawing, t: &cadcraft_doc::Text, value: &str, rotation: f64) -> Option<[Vec2; 4]> {
    let (font, mut p) = text_params(d, t, rotation);
    p.height = d.text_height(t);
    let (shaped, _, corners) = cadcraft_fonts::place_with_box(&font, value, &p);
    // Raw control bytes can decode to spaces. Only the already-shaped ink can distinguish that
    // invisible value from a real label without duplicating the decoder or shaping it again.
    let drawn = shaped.strokes.iter().any(|path| !path.is_empty()) || shaped.glyphs.iter().flatten().any(|path| !path.is_empty());
    drawn.then_some(corners)
}

/// [`place_text_entity`]'s font and parameters, at the rotation `rotation`.
fn text_params(d: &Drawing, t: &cadcraft_doc::Text, rotation: f64) -> (cadcraft_fonts::TextFont, cadcraft_fonts::TextParams) {
    let ts = text_style(d, &t.style);
    let font = style_font(&ts);
    let (h, v) = align(t.halign, t.valign);
    let p = cadcraft_fonts::TextParams {
        insert: t.insert.xy(),
        align_pt: t.align_pt.map(|p| p.xy()),
        height: t.height,
        rotation,
        width_factor: t.width_factor,
        oblique: t.oblique,
        h,
        v,
        backwards: t.backwards,
        upside_down: t.upside_down,
    };
    (font, p)
}

/// Lay out an MTEXT with its style's font, at the height it is laid out at
/// ([`Drawing::mtext_height`]).
pub fn layout_mtext_entity(d: &Drawing, t: &cadcraft_doc::MText) -> cadcraft_fonts::MTextLayout {
    layout_mtext_at(d, t, t.rotation)
}

pub(crate) fn layout_mtext_at(d: &Drawing, t: &cadcraft_doc::MText, rotation: f64) -> cadcraft_fonts::MTextLayout {
    cadcraft_fonts::layout_mtext_with(&t.contents, &mtext_params(d, t, rotation))
}

/// The oriented corners of the region the build draws MTEXT `t` in with `contents` (an attribute's
/// value replaces its stored contents, so the caller gives the text that actually draws): the
/// renderer's laid-out box — wrapping, line spacing, formatting and columns included — turned by
/// `rotation` about the insertion point. The layout is measured unrotated, so the box keeps the
/// text's orientation and a container transform can follow before the one reduction. Formatting
/// alone can have nominal layout bounds, but draws no ink and therefore supplies no target.
pub fn mtext_rect(d: &Drawing, t: &cadcraft_doc::MText, contents: &str, rotation: f64) -> Option<[Vec2; 4]> {
    let layout = cadcraft_fonts::layout_mtext_with(contents, &mtext_params(d, t, 0.0));
    // Layout bounds preserve wrapping and nominal line metrics. Selection also contains the
    // already-shaped ink: oblique strokes, accents and decorations can extend beyond that box.
    let ink = Bounds2::from_points(layout.strokes.iter().flatten().copied());
    if ink.is_empty() {
        return None;
    }
    let bounds = layout.bounds.union(&ink);
    let o = t.insert.xy();
    Some(bounds.corners().map(|q| o + (q - o).rotate(if rotation.is_finite() { rotation } else { 0.0 })))
}

/// The parameters [`layout_mtext_entity`] lays a text out with, at the rotation `rotation`.
fn mtext_params(d: &Drawing, t: &cadcraft_doc::MText, rotation: f64) -> cadcraft_fonts::MTextParams {
    let ts = text_style(d, &t.style);
    cadcraft_fonts::MTextParams {
        insert: t.insert.xy(),
        height: d.mtext_height(t),
        width: t.width,
        attach: t.attach,
        rotation,
        line_spacing: t.line_spacing,
        line_spacing_exact: t.line_spacing_exact,
        font: style_font(&ts),
        width_factor: ts.width_factor,
        oblique: ts.oblique,
        columns: t.columns.as_ref().map(|c| cadcraft_fonts::MTextColumnSpec {
            dynamic: c.kind == cadcraft_doc::MTextColumnType::Dynamic,
            count: usize::from(c.count.max(1)),
            gutter: c.gutter,
            height: c.height,
            heights: if c.kind == cadcraft_doc::MTextColumnType::Dynamic && !c.auto_height { c.heights.clone() } else { Vec::new() },
            reversed: c.flow_reversed,
        }),
    }
}

/// The ink of an MTEXT run with inline colour `c`: `rgb` (the object's) when there is none,
/// `layer` (its layer's) for ByLayer.
fn mtext_color(c: Option<cadcraft_fonts::MTextColor>, rgb: Ink, layer: Ink) -> Ink {
    match c {
        Some(cadcraft_fonts::MTextColor::Aci(256)) => layer,
        Some(cadcraft_fonts::MTextColor::Aci(i)) => {
            u8::try_from(i).ok().filter(|i| *i > 0).map(|i| ink(Color::Index(i), Color::Index(7), Color::Index(7))).unwrap_or(rgb)
        }
        Some(cadcraft_fonts::MTextColor::Rgb(v)) => {
            Ink { rgb: Rgb(((v >> 16) & 0xFF) as u8, ((v >> 8) & 0xFF) as u8, (v & 0xFF) as u8), aci7: false, aci: 0 }
        }
        None => rgb,
    }
}

/// Draw an MTEXT on `layer` in the object's ink `rgb`; runs coloured ByLayer inline take the
/// layer's ink.
pub(crate) fn mtext(b: &mut Builder, ctx: &Ctx, layer: &str, t: &cadcraft_doc::MText, rgb: Ink, lw: f32, upright: bool) {
    // The label's style, contents and columns are charged before the layout copies and shapes
    // them; a refused charge draws no text, not even a half-laid-out one.
    if !b.text_place(ctx.d, Some(&t.style), || crate::blocks::mtext_work(t)) {
        return;
    }
    let rotation = if upright { 0.0 } else { t.rotation };
    let l = layout_mtext_at(ctx.d, t, rotation);
    let layer_name = if layer == "0" { ctx.block_layer.as_deref().unwrap_or("0") } else { layer };
    let layer_color = ctx.layer_color(layer_name).unwrap_or(Color::Index(7));
    if b.opts.fill
        && let Some(bg) = &t.background
        && (bg.mask & 0x03) != 0
        && (rotation == 0.0 || !rotation.is_finite() || b.text_place(ctx.d, Some(&t.style), || crate::blocks::mtext_work(t)))
        && let tris = mtext_bg_tris(ctx.d, t, &l, bg.scale, rotation)
        && !tris.is_empty()
    {
        let n = b.list.prims.len();
        let use_mask = (bg.mask & 2) != 0 || bg.color.is_none();
        let fill_ink = match bg.color {
            Some(c) if !use_mask => ink(c, layer_color, ctx.block_color),
            _ => Ink { rgb: Rgb(255, 255, 255), aci7: false, aci: 0 },
        };
        b.tris(ctx, fill_ink, &tris);
        if use_mask {
            b.mask(n);
        }
    }
    let by_layer = ink(Color::ByLayer, layer_color, ctx.block_color);
    for p in &l.pieces {
        b.shaped(ctx, mtext_color(p.color, rgb, by_layer), lw, &p.shaped);
    }
}

/// The background's triangles: two per column, each column's box grown by its own text and the
/// border offset, so the gutters between columns stay unmasked.
fn mtext_bg_tris(d: &Drawing, t: &cadcraft_doc::MText, l: &cadcraft_fonts::MTextLayout, scale: f64, rotation: f64) -> Vec<cadcraft_geom::Vec2> {
    let rot = if rotation.is_finite() { rotation } else { 0.0 };
    let u_owned;
    let u = if rot == 0.0 {
        l
    } else {
        u_owned = layout_mtext_at(d, t, 0.0);
        &u_owned
    };
    let mut boxes = u.column_bounds.clone();
    // Each point grows the column nearest to it across: the last one starting at or left of it,
    // or the next one when that is closer.
    let mut starts: Vec<(f64, usize)> = boxes.iter().map(|c| c.min.x).zip(0..).collect();
    starts.sort_by(|a, b| a.0.total_cmp(&b.0));
    for stroke in &u.strokes {
        // The column of the stroke's point before this one. A stroke that goes on into another
        // column (text too wide for its own) crosses the gutter: the column it comes from grows
        // to its far end too, so the whole of it is behind that column's quad.
        let mut from: Option<usize> = None;
        for q in stroke {
            if !q.is_finite() {
                from = None;
                continue;
            }
            let k = starts.partition_point(|(x, _)| *x <= q.x);
            let next = starts.get(k).map(|&(x, i)| (x - q.x, i));
            let prev = k.checked_sub(1).and_then(|k| starts.get(k)).map(|&(_, i)| (boxes.get(i).map_or(0.0, |c| q.x - c.max.x), i));
            let nearest = match (prev, next) {
                (Some((past, i)), Some((short, j))) => {
                    if short < past {
                        j
                    } else {
                        i
                    }
                }
                (Some((_, i)), None) | (None, Some((_, i))) => i,
                (None, None) => break,
            };
            for column in [Some(nearest), from.filter(|i| *i != nearest)].into_iter().flatten() {
                if let Some(c) = boxes.get_mut(column) {
                    c.add(*q);
                }
            }
            from = Some(nearest);
        }
    }
    // The border is a factor of the height the text is laid out at, not of the stored one (a text
    // stored without a height is laid out at its style's or the drawing's text size).
    let gap = (scale - 1.0).clamp(0.0, 4.0) * d.mtext_height(t);
    let at = t.insert.xy();
    let (x, y) = (cadcraft_geom::Vec2::from_angle(rot), cadcraft_geom::Vec2::from_angle(rot).perp());
    let turn = |p: cadcraft_geom::Vec2| at + x * (p.x - at.x) + y * (p.y - at.y);
    let mut tris = Vec::with_capacity(boxes.len() * 6);
    for bounds in boxes {
        if !(bounds.width().is_finite() && bounds.height().is_finite()) || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
            continue;
        }
        let (lo, hi) = (bounds.min - cadcraft_geom::Vec2::new(gap, gap), bounds.max + cadcraft_geom::Vec2::new(gap, gap));
        let [p0, p1, p2, p3] = [lo, cadcraft_geom::Vec2::new(hi.x, lo.y), hi, cadcraft_geom::Vec2::new(lo.x, hi.y)].map(turn);
        tris.extend([p0, p1, p2, p0, p2, p3]);
    }
    tris
}

/// A TEXT's justification as the fonts' alignment (used where text is placed outside a build).
pub fn text_align(h: cadcraft_doc::HAlign, v: cadcraft_doc::VAlign) -> (cadcraft_fonts::Align, cadcraft_fonts::VAlign) {
    align(h, v)
}

fn align(h: cadcraft_doc::HAlign, v: cadcraft_doc::VAlign) -> (cadcraft_fonts::Align, cadcraft_fonts::VAlign) {
    use cadcraft_fonts::{Align as A, VAlign as V};
    let ha = match h {
        cadcraft_doc::HAlign::Left => A::Left,
        cadcraft_doc::HAlign::Center => A::Center,
        cadcraft_doc::HAlign::Right => A::Right,
        cadcraft_doc::HAlign::Aligned => A::Aligned,
        cadcraft_doc::HAlign::Middle => A::Middle,
        cadcraft_doc::HAlign::Fit => A::Fit,
    };
    let va = match v {
        cadcraft_doc::VAlign::Baseline => V::Baseline,
        cadcraft_doc::VAlign::Bottom => V::Bottom,
        cadcraft_doc::VAlign::Middle => V::Middle,
        cadcraft_doc::VAlign::Top => V::Top,
    };
    (ha, va)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::TextStyle;

    /// The drawing-owned style search is charged as it reads, so an oversized style table is
    /// refused before it is walked, not after.
    #[test]
    fn the_style_search_is_charged_before_each_style_is_read() {
        let mut d = Drawing::new_metric();
        for i in 0..64 {
            d.text_styles.push(TextStyle { name: format!("S{i}-{}", "x".repeat(4096)), ..Default::default() });
        }
        let mut read = 0usize;
        let mut charged = 0usize;
        let ok = charge_text_style(&d, "MISSING", &mut false, |n| {
            read += 1;
            charged = charged.saturating_add(n);
            charged <= 16_384
        });
        assert!(!ok, "a table past the allowance is refused");
        assert!(read < 64, "the search stopped as it read: {read} of 64 styles");
        assert!(charged > 0, "each comparison was charged before it ran");
        // A lookup the allowance covers still returns the style's own payload.
        let mut total = 0usize;
        let name = d.text_styles.get(3).map(|t| t.name.clone()).unwrap_or_default();
        assert!(charge_text_style(&d, &name, &mut false, |n| {
            total = total.saturating_add(n);
            true
        }));
        assert!(total >= 4096, "the found style's strings are charged: {total}");
    }

    /// The first entry matches, so a charge that stopped at the match would let the query reach the
    /// label layout and its by-name lookup. The whole style table is charged instead, so a tiny
    /// allowance refuses before any lookup in a large table can build the lazy name index.
    #[test]
    fn a_tiny_allowance_refuses_the_whole_style_table_before_the_layout() {
        let mut d = Drawing::new_metric();
        for i in 0..200 {
            d.text_styles.push(TextStyle { name: format!("S{i:03}"), font: "x".repeat(32), ..Default::default() });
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
}
