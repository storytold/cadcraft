use super::{Bounds2, Builder, Color, Ctx, Drawing, Ink, Rgb, ink};

/// The text style of an entity (Standard defaults when missing).
pub(crate) fn text_style(d: &Drawing, name: &str) -> cadcraft_doc::TextStyle {
    d.text_style(name).cloned().unwrap_or_default()
}

/// The font a text style draws with: its font file (TrueType, or an SHX font found by name),
/// its big font and its vertical flag.
pub fn style_font(ts: &cadcraft_doc::TextStyle) -> cadcraft_fonts::TextFont {
    cadcraft_fonts::TextFont::resolve_style(&ts.font, &ts.big_font, ts.vertical)
}

/// Shape a TEXT / ATTRIB / ATTDEF with its style's font and generation flags, at the height it is
/// drawn at ([`Drawing::text_height`]: a text stored without a height takes its style's or the
/// drawing's text size).
pub fn place_text_entity(d: &Drawing, t: &cadcraft_doc::Text, value: &str) -> (cadcraft_fonts::Shaped, Bounds2) {
    let (font, mut params) = text_params(d, t);
    params.height = d.text_height(t);
    cadcraft_fonts::place(&font, value, &params)
}

/// The dimensions used to display a two-point TEXT, ATTRIB or ATTDEF, for file writers.
pub fn fitted_text_entity(d: &Drawing, t: &cadcraft_doc::Text, value: &str) -> cadcraft_doc::Text {
    let (font, params) = text_params(d, t);
    let fitted = cadcraft_fonts::fit_params(&font, value, &params);
    cadcraft_doc::Text { height: fitted.height, rotation: fitted.rotation, width_factor: fitted.width_factor, ..t.clone() }
}

fn text_params(d: &Drawing, t: &cadcraft_doc::Text) -> (cadcraft_fonts::TextFont, cadcraft_fonts::TextParams) {
    let ts = text_style(d, &t.style);
    let font = style_font(&ts);
    let (h, v) = align(t.halign, t.valign);
    let p = cadcraft_fonts::TextParams {
        insert: t.insert.xy(),
        align_pt: t.align_pt.map(|p| p.xy()),
        height: t.height,
        rotation: t.rotation,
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
    cadcraft_fonts::layout_mtext_with(&t.contents, &mtext_params(d, t))
}

/// [`layout_mtext_entity`] without the geometry: the rows of text, where each starts and the
/// boxes, for a caller that draws nothing ([`cadcraft_fonts::layout_mtext_rows`]).
pub fn layout_mtext_rows_entity(d: &Drawing, t: &cadcraft_doc::MText) -> cadcraft_fonts::MTextLayout {
    cadcraft_fonts::layout_mtext_rows(&t.contents, &mtext_params(d, t))
}

/// The horizontal span `(min_u, max_u)` of an MTEXT's visible lines in unrotated coordinates
/// relative to `t.insert`, wrapped to `t.width` when set rather than padded to empty wrap space
/// ([`cadcraft_fonts::mtext_content_span`]).
pub fn mtext_content_span_entity(d: &Drawing, t: &cadcraft_doc::MText) -> Option<(f64, f64)> {
    cadcraft_fonts::mtext_content_span(&t.contents, &mtext_params(d, t))
}

/// The world-X span `(min_x, max_x)` of an MTEXT's visible content, wrapped to `t.width` when set
/// rather than padded out to empty wrap space. Falls back to the laid-out world-X bounds for
/// near-vertical text.
pub fn mtext_visible_x_span(d: &Drawing, t: &cadcraft_doc::MText) -> Option<(f64, f64)> {
    let rot = if t.rotation.is_finite() { t.rotation } else { 0.0 };
    let axis = cadcraft_geom::Vec2::from_angle(rot);
    if !axis.is_finite() {
        return None;
    }
    if axis.x.abs() > 1e-6 {
        let (u0, u1) = mtext_content_span_entity(d, t)?;
        let ax = t.insert.x + axis.x * u0;
        let bx = t.insert.x + axis.x * u1;
        return (ax.is_finite() && bx.is_finite()).then_some((ax.min(bx), ax.max(bx)));
    }
    let bounds = layout_mtext_rows_entity(d, t).bounds;
    (!bounds.is_empty() && bounds.min.x.is_finite() && bounds.max.x.is_finite()).then_some((bounds.min.x, bounds.max.x))
}

/// Horizontal direction (`+1.0` or `-1.0`) a text multileader's dogleg runs from its landing:
/// toward the visible text's world-X midpoint, falling back to `t.insert.x - m.landing.x`,
/// then to the text's attachment column.
pub fn mleader_text_dogleg_dir(d: &Drawing, m: &cadcraft_doc::MLeader, t: &cadcraft_doc::MText) -> f64 {
    let land_x = m.landing.x;
    if let Some((min_x, max_x)) = mtext_visible_x_span(d, t) {
        let mid_dx = (min_x + max_x) * 0.5 - land_x;
        if mid_dx.abs() > 1e-12 {
            return if mid_dx >= 0.0 { 1.0 } else { -1.0 };
        }
    }
    let ins_dx = t.insert.x - land_x;
    if ins_dx.abs() > 1e-12 {
        return if ins_dx >= 0.0 { 1.0 } else { -1.0 };
    }
    let col = (t.attach.clamp(1, 9) - 1) % 3;
    if col == 2 { -1.0 } else { 1.0 }
}

/// What an MTEXT is laid out by: its own sizes and its style's font.
fn mtext_params(d: &Drawing, t: &cadcraft_doc::MText) -> cadcraft_fonts::MTextParams {
    let ts = text_style(d, &t.style);
    cadcraft_fonts::MTextParams {
        insert: t.insert.xy(),
        height: d.mtext_height(t),
        width: t.width,
        attach: t.attach,
        rotation: t.rotation,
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
        break_long_words: false,
    }
}

/// The ink of an MTEXT run with inline colour `c`: `rgb` (the object's) when there is none,
/// `layer` (its layer's) for ByLayer.
pub(crate) fn mtext_color(c: Option<cadcraft_fonts::MTextColor>, rgb: Ink, layer: Ink) -> Ink {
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
pub(crate) fn mtext(b: &mut Builder, ctx: &Ctx, layer: &str, t: &cadcraft_doc::MText, rgb: Ink, lw: f32) {
    let l = layout_mtext_entity(ctx.d, t);
    let layer_name = if layer == "0" { ctx.block_layer.as_deref().unwrap_or("0") } else { layer };
    let layer_color = ctx.layer_color(layer_name).unwrap_or(Color::Index(7));
    if b.opts.fill
        && let Some(bg) = &t.background
        && let tris = mtext_background(ctx.d, t, &l)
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

/// The triangles an MTEXT laid out as `l` ([`layout_mtext_entity`]) draws behind its letters:
/// none when its background is off.
pub fn mtext_background(d: &Drawing, t: &cadcraft_doc::MText, l: &cadcraft_fonts::MTextLayout) -> Vec<cadcraft_geom::Vec2> {
    match &t.background {
        Some(bg) if (bg.mask & 0x03) != 0 => mtext_bg_tris(d, t, l, bg.scale),
        _ => Vec::new(),
    }
}

/// The background's triangles: two per column, each column's box grown by its own text and the
/// border offset, so the gutters between columns stay unmasked.
fn mtext_bg_tris(d: &Drawing, t: &cadcraft_doc::MText, l: &cadcraft_fonts::MTextLayout, scale: f64) -> Vec<cadcraft_geom::Vec2> {
    let rot = if t.rotation.is_finite() { t.rotation } else { 0.0 };
    let u_owned;
    let u = if rot == 0.0 {
        l
    } else {
        u_owned = layout_mtext_entity(d, &cadcraft_doc::MText { rotation: 0.0, background: None, ..t.clone() });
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
