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

/// Transcode a single-line TEXT / ATTRIB / ATTDEF value for display under `ts`.
pub fn display_text<'a>(ts: &cadcraft_doc::TextStyle, value: &'a str) -> std::borrow::Cow<'a, str> {
    let hint = cadcraft_fonts::legacy_encoding::font_hint(&[&ts.font]);
    cadcraft_fonts::legacy_encoding::transcode(value, hint)
}

/// Transcode an MTEXT / TABLE cell markup string for display under `style` in `d`.
pub fn display_mtext<'a>(d: &Drawing, style: &str, contents: &'a str) -> std::borrow::Cow<'a, str> {
    let ts = text_style(d, style);
    let hint = cadcraft_fonts::legacy_encoding::font_hint(&[&ts.font]);
    transcode_mtext(contents, hint)
}

/// Shape a TEXT / ATTRIB / ATTDEF with its style's font and generation flags, at the height it is
/// drawn at ([`Drawing::text_height`]: a text stored without a height takes its style's or the
/// drawing's text size).
pub fn place_text_entity(d: &Drawing, t: &cadcraft_doc::Text, value: &str) -> (cadcraft_fonts::Shaped, Bounds2) {
    let ts = text_style(d, &t.style);
    let (font, mut params) = text_params_for(&ts, t);
    params.height = d.text_height(t);
    let transcoded = display_text(&ts, value);
    cadcraft_fonts::place(&font, &transcoded, &params)
}

/// The dimensions used to display a two-point TEXT, ATTRIB or ATTDEF, for file writers.
pub fn fitted_text_entity(d: &Drawing, t: &cadcraft_doc::Text, value: &str) -> cadcraft_doc::Text {
    let ts = text_style(d, &t.style);
    let (font, params) = text_params_for(&ts, t);
    let transcoded = display_text(&ts, value);
    let fitted = cadcraft_fonts::fit_params(&font, &transcoded, &params);
    cadcraft_doc::Text { height: fitted.height, rotation: fitted.rotation, width_factor: fitted.width_factor, ..t.clone() }
}

fn text_params_for(ts: &cadcraft_doc::TextStyle, t: &cadcraft_doc::Text) -> (cadcraft_fonts::TextFont, cadcraft_fonts::TextParams) {
    let font = style_font(ts);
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
    let ts = text_style(d, &t.style);
    let params = cadcraft_fonts::MTextParams {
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
    };
    let transcoded = display_mtext(d, &t.style, &t.contents);
    cadcraft_fonts::layout_mtext_with(&transcoded, &params)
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
        && (bg.mask & 0x03) != 0
        && let tris = mtext_bg_tris(ctx.d, t, &l, bg.scale)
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

/// Transcode an MTEXT string preserving formatting and control codes (e.g. `\c16711680;`, `\C1;`,
/// `\H2.5;`, `\P`, `\L`, `\l`, `\S...;`). Only text runs between markup codes are transcoded.
pub fn transcode_mtext<'a>(contents: &'a str, hint: Option<&str>) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;
    if contents.is_empty() || cadcraft_fonts::legacy_encoding::is_legacy_font_hint_disabled() {
        return Cow::Borrowed(contents);
    }
    if !contents.contains('\\') && !contents.contains('{') && !contents.contains('}') {
        return cadcraft_fonts::legacy_encoding::transcode(contents, hint);
    }
    let base_hint = hint.and_then(|h| cadcraft_fonts::legacy_encoding::font_hint(&[h]));
    if base_hint.is_none() && !contents.contains("\\f") && !contents.contains("\\F") {
        return Cow::Borrowed(contents);
    }

    let mut out = String::with_capacity(contents.len());
    let chars: Vec<char> = contents.chars().collect();
    let mut i = 0;
    let mut text_run = String::new();
    let mut current_hint: Option<String> = base_hint.map(str::to_string);
    let mut hint_stack: Vec<Option<String>> = Vec::new();
    let mut changed = false;

    let flush_text = |run: &mut String, out: &mut String, h: Option<&str>, changed: &mut bool| {
        if !run.is_empty() {
            let transcoded = cadcraft_fonts::legacy_encoding::transcode(run, h);
            if matches!(transcoded, Cow::Owned(_)) {
                *changed = true;
            }
            out.push_str(&transcoded);
            run.clear();
        }
    };

    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' => {
                let Some(code) = chars.get(i + 1).copied() else {
                    flush_text(&mut text_run, &mut out, current_hint.as_deref(), &mut changed);
                    out.push('\\');
                    i += 1;
                    continue;
                };
                match code {
                    // 1. Argument-less 2-character control codes and toggles (no ';' needed)
                    'P' | 'N' | '~' | '\\' | '{' | '}' | 'L' | 'l' | 'O' | 'o' | 'K' | 'k' | 'X' | 'x' => {
                        flush_text(&mut text_run, &mut out, current_hint.as_deref(), &mut changed);
                        out.push('\\');
                        out.push(code);
                        i += 2;
                    }
                    // Stacked fraction: \S <top> <sep> <bottom> ;
                    'S' => {
                        flush_text(&mut text_run, &mut out, current_hint.as_deref(), &mut changed);
                        out.push('\\');
                        out.push('S');
                        let mut j = i + 2;
                        let mut stack_content = String::new();
                        let mut has_semi = false;
                        while let Some(&ch) = chars.get(j) {
                            j += 1;
                            if ch == ';' {
                                has_semi = true;
                                break;
                            }
                            stack_content.push(ch);
                        }
                        if let Some(sep_idx) = stack_content.find(['^', '/', '#']) {
                            let sep = &stack_content[sep_idx..=sep_idx];
                            let top = &stack_content[..sep_idx];
                            let bottom = &stack_content[sep_idx + 1..];
                            let t_top = cadcraft_fonts::legacy_encoding::transcode(top, current_hint.as_deref());
                            let t_bottom = cadcraft_fonts::legacy_encoding::transcode(bottom, current_hint.as_deref());
                            if matches!(t_top, Cow::Owned(_)) || matches!(t_bottom, Cow::Owned(_)) {
                                changed = true;
                            }
                            out.push_str(&t_top);
                            out.push_str(sep);
                            out.push_str(&t_bottom);
                        } else {
                            let t_stack = cadcraft_fonts::legacy_encoding::transcode(&stack_content, current_hint.as_deref());
                            if matches!(t_stack, Cow::Owned(_)) {
                                changed = true;
                            }
                            out.push_str(&t_stack);
                        }
                        if has_semi {
                            out.push(';');
                        }
                        i = j;
                    }
                    // Unterminated escapes: \U+XXXX (4 hex digits) and \M+NXXXX (5 hex digits)
                    'U' | 'M' if chars.get(i + 2) == Some(&'+') => {
                        flush_text(&mut text_run, &mut out, current_hint.as_deref(), &mut changed);
                        let digits = if code == 'U' { 4 } else { 5 };
                        let mut j = i + 3;
                        while j < i + 3 + digits && chars.get(j).is_some_and(|c| c.is_ascii_hexdigit()) {
                            j += 1;
                        }
                        for &ch in &chars[i..j] {
                            out.push(ch);
                        }
                        i = j;
                    }
                    // Codes with arguments terminated by ';' (\f, \F, \H, \W, \Q, \C, \c, \A, \T, \p)
                    'f' | 'F' | 'H' | 'W' | 'Q' | 'C' | 'c' | 'A' | 'T' | 'p' => {
                        flush_text(&mut text_run, &mut out, current_hint.as_deref(), &mut changed);
                        let start = i;
                        let mut j = i + 2;
                        while let Some(&ch) = chars.get(j) {
                            j += 1;
                            if ch == ';' {
                                break;
                            }
                        }
                        // Check if this is an in-line font switch \f<font_name>...;
                        if (code == 'f' || code == 'F') && j > start + 3 {
                            let font_spec: String = chars[start + 2..j.saturating_sub(1)].iter().collect();
                            let font_name = font_spec.split('|').next().unwrap_or("").trim();
                            if cadcraft_fonts::legacy_encoding::font_hint(&[font_name]).is_some() {
                                current_hint = Some(font_name.to_string());
                            } else if !font_name.is_empty() {
                                current_hint = None;
                            }
                        }
                        for k in start..j {
                            if let Some(&ch) = chars.get(k) {
                                out.push(ch);
                            }
                        }
                        i = j;
                    }
                    // Unknown escape codes (e.g. `\?`): keep literal and continue transcoding following text
                    _ => {
                        flush_text(&mut text_run, &mut out, current_hint.as_deref(), &mut changed);
                        out.push('\\');
                        out.push(code);
                        i += 2;
                    }
                }
            }
            '{' => {
                flush_text(&mut text_run, &mut out, current_hint.as_deref(), &mut changed);
                if hint_stack.len() < 256 {
                    hint_stack.push(current_hint.clone());
                }
                out.push('{');
                i += 1;
            }
            '}' => {
                flush_text(&mut text_run, &mut out, current_hint.as_deref(), &mut changed);
                if let Some(h) = hint_stack.pop() {
                    current_hint = h;
                }
                out.push('}');
                i += 1;
            }
            _ => {
                text_run.push(c);
                i += 1;
            }
        }
    }
    flush_text(&mut text_run, &mut out, current_hint.as_deref(), &mut changed);
    if changed { Cow::Owned(out) } else { Cow::Borrowed(contents) }
}
