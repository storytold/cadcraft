//! The in-place MTEXT editor: while MTEXT asks for its text, a text box opens on the canvas at
//! the text's location and width with a formatting toolbar (font, height, bold, italic,
//! underline, overline, colour, alignment, lists, tabs) and a ruler for the paragraph's indents
//! and tab stops. The text and its formats live in the engine's
//! [`cadcraft_engine::mtext_edit::Formatted`]; this file only draws and forwards edits. TEXTEDIT
//! (and so a double-click) on an existing MTEXT opens it here with its contents (#842).

use std::sync::Arc;

use cadcraft_engine::mtext_edit::{CharFmt, Flag, Formatted, ListStyle, MTextColor, ParaAlign, TabKind};
use egui::text::{CCursor, CCursorRange, LayoutJob};
use egui::{Align2, Color32, FontId, Rect, RichText, Sense, Shape, Stroke, TextFormat, pos2, vec2};

use crate::CadApp;
use crate::theme::Tokens;

/// Smallest and largest size of the text in the box, in points: the box stays readable at any zoom.
const MIN_PX: f32 = 13.0;
const MAX_PX: f32 = 36.0;
/// Families the font list offers besides the one set in the text.
const FAMILIES: [&str; 6] = ["Arial", "Times New Roman", "Courier New", "Verdana", "Georgia", "Calibri"];
/// The standard colours (ACI 1..=7) of the colour menu.
const SWATCHES: [u16; 7] = [1, 2, 3, 4, 5, 6, 7];
/// Ruler snap, in text heights.
const SNAP: f64 = 0.25;
/// Size of a stacked fraction's text against the line's.
const STACK_SCALE: f32 = 0.7;

/// The room a stacked fraction takes in the text box: its wider part and a little space.
fn stack_width(fs: &mut egui::epaint::FontsView<'_>, top: &str, bottom: &str, small: &FontId, size: f32) -> f32 {
    let wt = fs.layout_no_wrap(top.to_string(), small.clone(), Color32::WHITE).size().x;
    let wb = fs.layout_no_wrap(bottom.to_string(), small.clone(), Color32::WHITE).size().x;
    wt.max(wb) + size * 0.3
}

/// Keep the actual diameter character in editable text even without optional fonts.
/// This original circle-and-slash rasterizer is a last fallback, after installed fonts.
pub(crate) fn install_diameter_glyph(ctx: &egui::Context) {
    ctx.add_glyph_rasterizer(egui::GlyphRasterizer::new("cadcraft::diameter", |request| {
        if request.cluster != "⌀" || !request.font_size_px.is_finite() || !(1.0..=1024.0).contains(&request.font_size_px) {
            return None;
        }
        let size = request.font_size_px;
        let side = (size * 0.8).ceil() as usize + 2;
        let center = vec2(1.0 + size * 0.4, 1.0 + size * 0.4);
        let radius = size * 0.3;
        let half_stroke = (size * 0.05).max(1.0) * 0.5;
        let start = center + vec2(-radius, radius);
        let segment = vec2(2.0 * radius, -2.0 * radius);
        let mut pixels = Vec::with_capacity(side * side);
        for y in 0..side {
            for x in 0..side {
                let point = vec2(x as f32 + 0.5, y as f32 + 0.5);
                let ring_distance = ((point - center).length() - radius).abs();
                let along = ((point - start).dot(segment) / segment.length_sq()).clamp(0.0, 1.0);
                let slash_distance = (point - (start + segment * along)).length();
                let alpha = ((half_stroke + 0.5 - ring_distance.min(slash_distance)).clamp(0.0, 1.0) * 255.0).round() as u8;
                pixels.push(Color32::from_white_alpha(alpha));
            }
        }
        Some(egui::RasterizedGlyph {
            bitmap: egui::GlyphBitmap {
                image: egui::ColorImage::new([side, side], pixels),
                offset_px: vec2(0.0, -size * 0.8 - 1.0),
                is_color: false,
            },
            advance_px: size * 0.85 + 2.0,
        })
    }));
}

#[derive(Clone)]
struct State {
    fmt: Formatted,
    /// Format of the next typed character when nothing is selected.
    typing: CharFmt,
    /// Caret the `typing` format was set for.
    typing_at: usize,
    /// Height of the toolbar and ruler above the text box (last frame).
    top: f32,
    /// Selection (characters) of the last frame, for toolbar actions of this one.
    sel: (usize, usize),
    /// A caret position to set on the text box in the next frame (after a toolbar insertion).
    caret: Option<usize>,
    /// The text box has had keyboard focus: it takes it once when the editor opens, so typing
    /// goes into the text, not to the command line.
    focused: bool,
    /// The MTEXT the state was made for (its insertion point and contents when it opened): a
    /// state kept for another one is not reused, so one MTEXT's text never goes to the next.
    target: Option<(cadcraft_engine::geom::Vec3, String)>,
}

fn state_id() -> egui::Id {
    egui::Id::unique("mtext_editor_state")
}

fn edit_id() -> egui::Id {
    egui::Id::unique("mtext_editor_text")
}

/// The ACI index or true colour as a screen colour.
fn color32(c: MTextColor) -> Color32 {
    let rgb = match c {
        MTextColor::Aci(v) => cadcraft_color::aci_rgb(u8::try_from(v).unwrap_or(7)),
        MTextColor::Rgb(v) => cadcraft_color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8),
    };
    Color32::from_rgb(rgb.0, rgb.1, rgb.2)
}

/// A run's screen colour: `default` (the theme's text) when it has no inline colour or is ByLayer.
fn run_color32(c: Option<MTextColor>, default: Color32) -> Color32 {
    match c {
        None | Some(MTextColor::Aci(256)) => default,
        Some(c) => color32(c),
    }
}

/// The RGB picker's start value: the colour the run's swatch shows.
fn picker_rgb(c: Option<MTextColor>, default: Color32) -> [u8; 3] {
    let k = run_color32(c, default);
    [k.r(), k.g(), k.b()]
}

/// Show the editor while MTEXT, or TEXTEDIT on an MTEXT, collects its text; clears its state
/// when neither is running.
pub fn show(app: &mut CadApp, ctx: &egui::Context) {
    let mtext = app.session.editing_mtext();
    let asking = app.session.current_prompt().is_some_and(|p| p.accept.text && !p.accept.point);
    let (Some(mt), true) = (mtext, asking) else {
        ctx.data_mut(|d| d.remove::<State>(state_id()));
        return;
    };
    let t = Tokens::get();
    let (rect, scale) = app.canvas.xf.map_or((ctx.content_rect(), 20.0), |x| (x.rect, x.scale.max(1e-6)));
    // A table cell (TABLEDIT): Enter and Tab keep the text and go on to the next cell,
    // Alt+Enter breaks the line, as in AutoCAD's table cells.
    let cell = app.session.running.as_ref().is_some_and(|r| r.id == "tabledit");
    let target = (mt.insert, mt.contents.clone());
    let kept = ctx.data_mut(|d| d.get_temp::<State>(state_id())).filter(|st| st.target.as_ref() == Some(&target));
    let mut st = kept.unwrap_or_else(|| {
        // An existing MTEXT (TEXTEDIT) or table cell starts with its contents and their formats.
        let mut fmt = if mt.contents.is_empty() { Formatted::default() } else { Formatted::from_contents_with_height(&mt.contents, Some(mt.height)) };
        if let Some(f) = app.session.doc().ok().and_then(|d| d.text_style(&mt.style).map(|s| s.font.clone())) {
            // A family name, not a font file (`txt.shx`, `arial.ttf`).
            if !f.is_empty() && !f.contains('.') {
                fmt.base_font = f;
            }
        }
        // An existing text opens with the caret at its end.
        let caret = (!fmt.is_empty()).then(|| fmt.len());
        State { fmt, typing: CharFmt::default(), typing_at: 0, top: 70.0, sel: (0, 0), caret, focused: false, target: Some(target.clone()) }
    });
    let base_h = if mt.height > 0.0 { mt.height } else { 0.2 };
    let px = ((base_h * scale) as f32).clamp(MIN_PX, MAX_PX);
    let width = if mt.width > 0.0 { ((mt.width * scale) as f32).clamp(280.0, rect.width().max(280.0) * 0.9) } else { 380.0 };
    // The box's top-left corner on screen (rotation is ignored while editing).
    let code = usize::from(mt.attach.clamp(1, 9) - 1);
    let (col, row) = ((code % 3) as f64, (code / 3) as f64);
    let ww = f64::from(width) / scale;
    let corner = cadcraft_geom::Vec2::new(mt.insert.x - col * ww / 2.0, mt.insert.y + row * base_h * 2.0);
    let at = app.canvas.xf.map_or(rect.center(), |x| x.to_screen(corner));
    let max_x = (rect.right() - width - 8.0).max(rect.left());
    let pos = pos2(at.x.clamp(rect.left(), max_x), at.y.clamp(rect.top() + st.top, (rect.bottom() - 120.0).max(rect.top() + st.top)));

    let mut done = Done::No;
    if cell {
        let next = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab) || i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        if next {
            done = Done::Ok;
        }
    }
    let top_start = pos.y - st.top;
    egui::Area::new(egui::Id::unique("mtext_editor_area")).order(egui::Order::Foreground).fixed_pos(pos2(pos.x, top_start)).show(ctx, |ui| {
        egui::Frame::NONE.fill(t.panel).stroke(Stroke::new(1.0, t.accent)).inner_margin(egui::Margin::same(0)).show(ui, |ui| {
            ui.set_width(width);
            let y0 = ui.cursor().top();
            toolbar(ui, &mut st, base_h);
            ruler(ui, &mut st, px, width, base_h);
            fraction_row(ui, &mut st);
            st.top = ui.cursor().top() - y0;
            text_box(ui, &mut st, base_h, px, width, &t);
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                if ui.button(crate::tl!("OK")).clicked() {
                    done = Done::Ok;
                }
                if ui.button(crate::tl!("Cancel")).clicked() {
                    done = Done::Cancel;
                }
                let finish = if cell {
                    crate::tl!("Enter or Tab: next cell, Alt+Enter: new line, Esc: done")
                } else if ui.ctx().os().is_mac() {
                    crate::tl!("⌘↩ to finish")
                } else {
                    crate::tl!("Ctrl+Enter to finish")
                };
                ui.label(RichText::new(finish).small().color(t.text_dim));
            });
        });
    });
    // Esc or Ctrl+Enter while a shortcut is being recorded is the recorder's.
    let recording = crate::keys::recording(ctx);
    if !recording && crate::framework::escape_pressed(ctx) {
        done = Done::Cancel;
    } else if !recording && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter)) {
        done = Done::Ok;
    }
    match done {
        Done::No => {
            ctx.data_mut(|d| d.insert_temp(state_id(), st));
        }
        Done::Ok => {
            ctx.data_mut(|d| d.remove::<State>(state_id()));
            // The editor holds the whole contents: one input, then Enter ends MTEXT's text entry.
            // A table cell takes its text even when emptied.
            // Emptied while editing an existing MTEXT: it keeps its text (Enter), as TEXTEDIT
            // keeps it for an empty answer, and for one left unchanged (no undo step).
            let textedit = app.session.running.as_ref().is_some_and(|r| r.id == "textedit");
            let contents = st.fmt.to_contents();
            let unchanged = textedit && Formatted::leaves_unchanged(&mt.contents, Some(mt.height), &contents);
            if cell {
                if let Err(e) = app.session.input(cadcraft_engine::Input::Text(contents)) {
                    app.session.echo(e.to_string());
                }
            } else if !st.fmt.is_empty() && !unchanged {
                let _ = app.session.input(cadcraft_engine::Input::Text(contents));
            } else if textedit {
                let _ = app.session.input(cadcraft_engine::Input::Enter);
            }
            if app.session.running.as_ref().is_some_and(|r| r.id == "mtext") {
                let _ = app.session.input(cadcraft_engine::Input::Enter);
            }
        }
        Done::Cancel => {
            ctx.data_mut(|d| d.remove::<State>(state_id()));
            app.session.cancel();
        }
    }
}

#[derive(PartialEq)]
enum Done {
    No,
    Ok,
    Cancel,
}

/// Change the selected characters' format, or the next typed ones' when nothing is selected.
fn change(st: &mut State, f: impl Fn(&mut CharFmt)) {
    let (a, b) = st.sel;
    if a == b {
        f(&mut st.typing);
    } else {
        st.fmt.edit(a.min(b)..a.max(b), f);
    }
}

fn current(st: &State) -> CharFmt {
    let (a, b) = st.sel;
    if a == b { st.typing.clone() } else { st.fmt.fmt_at(a.min(b)) }
}

fn toggle(st: &mut State, flag: Flag) {
    let (a, b) = st.sel;
    if a == b {
        let on = !flag_of(&st.typing, flag);
        change(st, |c| set_flag(c, flag, on));
    } else {
        st.fmt.toggle(a.min(b)..a.max(b), flag);
    }
}

fn flag_of(c: &CharFmt, f: Flag) -> bool {
    match f {
        Flag::Bold => c.bold,
        Flag::Italic => c.italic,
        Flag::Underline => c.underline,
        Flag::Overline => c.overline,
    }
}

fn set_flag(c: &mut CharFmt, f: Flag, on: bool) {
    match f {
        Flag::Bold => c.bold = on,
        Flag::Italic => c.italic = on,
        Flag::Underline => c.underline = on,
        Flag::Overline => c.overline = on,
    }
}

/// MTEXT formatting toolbar for the current selection: font, height, bold/italic/underline/overline, colour, alignment, lists, tab, degree/plus-minus and Diameter. Font, bold/italic/underline/overline, ByLayer/object/palette colour, alignment, list, tab and special-character changes refocus the editor; height and custom RGB colour changes do not.
fn toolbar(ui: &mut egui::Ui, st: &mut State, base_h: f64) {
    let cur = current(st);
    let range = st.sel.0.min(st.sel.1)..st.sel.0.max(st.sel.1);
    let mut refocus = false;
    ui.horizontal_wrapped(|ui| {
        ui.add_space(4.0);
        // Font
        let shown = cur.font.clone().unwrap_or_else(|| st.fmt.base_font.clone());
        egui::ComboBox::from_id_salt("mtext_font")
            .width(120.0)
            .selected_text(shown.clone())
            .show_ui(ui, |ui| {
                for fam in FAMILIES.iter().map(ToString::to_string).chain(cur.font.clone().filter(|f| !FAMILIES.contains(&f.as_str()))) {
                    if ui.selectable_label(shown == fam, &fam).clicked() {
                        change(st, |c| c.font = Some(fam.clone()));
                        refocus = true;
                    }
                }
            })
            .response
            .accessible_name(crate::tl!("Font"));
        // Height
        let mut h = cur.height.unwrap_or(base_h);
        if height_field(ui, &mut h, base_h) {
            let none = (h - base_h).abs() < 1e-9;
            change(st, |c| {
                c.height = (!none).then_some(h);
                c.height_rel = None;
            });
        }
        ui.separator();
        for (flag, label, tip) in [
            (Flag::Bold, RichText::new("B").strong(), crate::tl!("Bold")),
            (Flag::Italic, RichText::new("I").italics(), crate::tl!("Italic")),
            (Flag::Underline, RichText::new("U").underline(), crate::tl!("Underline")),
            (Flag::Overline, RichText::new("O").strikethrough(), crate::tl!("Overline")),
        ] {
            if ui.selectable_label(flag_of(&cur, flag), label).on_hover_text(tip).clicked() {
                toggle(st, flag);
                refocus = true;
            }
        }
        // Colour
        let swatch_default = ui.visuals().text_color();
        let swatch = run_color32(cur.color, swatch_default);
        ui.menu_button(RichText::new("A").color(swatch).strong(), |ui| {
            if ui.button(crate::tl!("ByLayer")).clicked() {
                change(st, |c| c.color = Some(MTextColor::Aci(256)));
                refocus = true;
                ui.close();
            }
            // No inline colour: the run is drawn in the MTEXT's own colour, which is not ByBlock (the block reference's colour).
            if ui.button(crate::tl!("Object color")).clicked() {
                change(st, |c| c.color = None);
                refocus = true;
                ui.close();
            }
            ui.horizontal(|ui| {
                for v in SWATCHES {
                    let (r, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                    ui.painter().rect_filled(r, 2.0, color32(MTextColor::Aci(v)));
                    if resp.clicked() {
                        change(st, |c| c.color = Some(MTextColor::Aci(v)));
                        refocus = true;
                        ui.close();
                    }
                }
            });
            let mut rgb = picker_rgb(cur.color, swatch_default);
            if ui.color_edit_button_srgb(&mut rgb).changed() {
                let v = (u32::from(rgb[0]) << 16) | (u32::from(rgb[1]) << 8) | u32::from(rgb[2]);
                change(st, |c| c.color = Some(MTextColor::Rgb(v)));
            }
        })
        .response
        .accessible_name(crate::tl!("Text color"))
        .on_hover_text(crate::tl!("Text color"));
        ui.separator();
        // Paragraph alignment
        let para = st.fmt.para(st.fmt.paragraph_of(range.start));
        for (al, tip) in [
            (ParaAlign::Left, crate::tl!("Left")),
            (ParaAlign::Center, crate::tl!("Center")),
            (ParaAlign::Right, crate::tl!("Right")),
            (ParaAlign::Justify, crate::tl!("Justify")),
        ] {
            let on = para.align == al;
            if formatting_button(ui, FormattingIcon::Align(al), tip, on) {
                st.fmt.edit_paras(range.clone(), |p| p.align = if on { ParaAlign::Default } else { al });
                refocus = true;
            }
        }
        ui.separator();
        // Lists and special characters
        if formatting_button(ui, FormattingIcon::Bullets, crate::tl!("Bulleted list"), false) {
            st.fmt.make_list(range.clone(), ListStyle::Bullet, 3.0 * base_h);
            refocus = true;
        }
        if formatting_button(ui, FormattingIcon::Numbers, crate::tl!("Numbered list"), false) {
            st.fmt.make_list(range.clone(), ListStyle::Number, 3.0 * base_h);
            refocus = true;
        }
        // Stack: the selected `a/b` (or `a#b`, `a^b`) becomes a fraction, a selected fraction
        // (or the one before the caret) text again.
        if ui.button("a⁄b").on_hover_text(crate::tl!("Stack")).clicked() {
            let chars: Vec<char> = st.fmt.text().chars().collect();
            let stacked: Vec<usize> = if range.is_empty() {
                range.start.checked_sub(1).filter(|i| chars.get(*i).is_some_and(|c| st.fmt.stack_of(*c).is_some())).into_iter().collect()
            } else {
                range.clone().filter(|i| chars.get(*i).is_some_and(|c| st.fmt.stack_of(*c).is_some())).collect()
            };
            if stacked.is_empty() {
                if st.fmt.stack(range.clone()) {
                    st.sel = (range.start + 1, range.start + 1);
                    st.caret = Some(range.start + 1);
                }
            } else {
                for i in stacked.into_iter().rev() {
                    st.fmt.unstack(i);
                }
                let end = st.fmt.len().min(range.end.max(range.start + 1) + 64);
                st.caret = Some(end.min(st.fmt.len()));
            }
            refocus = true;
        }
        if formatting_button(ui, FormattingIcon::Tab, crate::tl!("Insert tab"), false) {
            insert(st, "\t");
            refocus = true;
        }
        for (glyph, tip, code) in [("°", crate::tl!("Degree"), "°"), ("±", crate::tl!("Plus/minus"), "±")] {
            if ui.button(glyph).on_hover_text(tip).clicked() {
                insert(st, code);
                refocus = true;
            }
        }
        if diameter_button(ui) {
            insert(st, "⌀");
            refocus = true;
        }
    });
    if refocus {
        ui.ctx().memory_mut(|m| m.request_focus(edit_id()));
    }
}

/// The stacked fraction the caret is at (just before or after it) or the selection is.
fn fraction_at(st: &State) -> Option<usize> {
    let chars: Vec<char> = st.fmt.text().chars().collect();
    let is = |i: usize| chars.get(i).is_some_and(|c| st.fmt.stack_of(*c).is_some());
    let (a, b) = (st.sel.0.min(st.sel.1), st.sel.0.max(st.sel.1));
    if b == a + 1 && is(a) {
        return Some(a);
    }
    if a != b {
        return None;
    }
    a.checked_sub(1).filter(|i| is(*i)).or_else(|| is(a).then_some(a))
}

/// With the caret at a stacked fraction: its upper and lower text and its separator, to edit
/// apart (AutoCAD's Stack Properties).
fn fraction_row(ui: &mut egui::Ui, st: &mut State) {
    let Some(i) = fraction_at(st) else { return };
    let Some((mut top, mut sep, mut bottom)) = st.fmt.text().chars().nth(i).and_then(|c| st.fmt.stack_of(c)) else { return };
    let w = ((ui.available_width() - 170.0) / 2.0).max(80.0);
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(crate::tl!("Fraction:"));
        changed |= ui
            .add(egui::TextEdit::singleline(&mut top).id_salt("mtext_stack_top").desired_width(w))
            .on_hover_text(crate::tl!("Upper text"))
            .changed();
        egui::ComboBox::from_id_salt("mtext_stack_sep").width(36.0).selected_text(sep.to_string()).show_ui(ui, |ui| {
            for (c, tip) in [('/', crate::tl!("Horizontal bar")), ('#', crate::tl!("Diagonal bar")), ('^', crate::tl!("No bar (tolerance)"))] {
                changed |= ui.selectable_value(&mut sep, c, format!("{c}  {tip}")).changed();
            }
        });
        changed |= ui
            .add(egui::TextEdit::singleline(&mut bottom).id_salt("mtext_stack_bottom").desired_width(w))
            .on_hover_text(crate::tl!("Lower text"))
            .changed();
    });
    if changed {
        st.fmt.set_stack(i, &top, sep, &bottom);
    }
}

/// Formatting marks use geometry so the toolbar works with the bundled font stack on web too.
enum FormattingIcon {
    Align(ParaAlign),
    Bullets,
    Numbers,
    Tab,
}

/// Glyph-only MTEXT toolbar button: paints `icon`, exposes `label` as its accessible name and tooltip, and returns whether it was clicked.
fn formatting_button(ui: &mut egui::Ui, icon: FormattingIcon, label: &str, selected: bool) -> bool {
    let response = ui
        .add(egui::Button::new(" ").selected(selected).min_size(vec2(22.0, ui.spacing().interact_size.y)))
        .accessible_name(label)
        .on_hover_text(label);
    let painter = ui.painter();
    let c = response.rect.center();
    let color = if response.enabled() { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
    let stroke = Stroke::new(1.2, color);
    match icon {
        FormattingIcon::Align(align) => {
            for row in 0..3 {
                let width = if row == 1 && align != ParaAlign::Justify { 8.0 } else { 14.0 };
                let x = match align {
                    ParaAlign::Center => -width / 2.0,
                    ParaAlign::Right => 7.0 - width,
                    _ => -7.0,
                };
                let y = (row as f32 - 1.0) * 4.0;
                painter.line_segment([c + vec2(x, y), c + vec2(x + width, y)], stroke);
            }
        }
        FormattingIcon::Bullets | FormattingIcon::Numbers => {
            for row in 0..3 {
                let y = (row as f32 - 1.0) * 5.0;
                if matches!(icon, FormattingIcon::Bullets) {
                    painter.circle_filled(c + vec2(-6.0, y), 1.2, color);
                } else {
                    painter.text(c + vec2(-6.0, y), Align2::CENTER_CENTER, (row + 1).to_string(), FontId::proportional(7.0), color);
                }
                painter.line_segment([c + vec2(-2.0, y), c + vec2(7.0, y)], stroke);
            }
        }
        FormattingIcon::Tab => {
            for [a, b] in [
                [vec2(-7.0, 0.0), vec2(4.0, 0.0)],
                [vec2(0.0, -4.0), vec2(4.0, 0.0)],
                [vec2(0.0, 4.0), vec2(4.0, 0.0)],
                [vec2(7.0, -5.0), vec2(7.0, 5.0)],
            ] {
                painter.line_segment([c + a, c + b], stroke);
            }
        }
    }
    response.clicked()
}

/// The MTEXT toolbar's height field. It has no visible caption, so the AccessKit label carries
/// the meaning of its hover tooltip; a tooltip alone leaves an unnamed spin button.
fn height_field(ui: &mut egui::Ui, height: &mut f64, base_h: f64) -> bool {
    ui.add(egui::DragValue::new(height).speed(base_h * 0.02).range(base_h * 0.05..=base_h * 50.0).max_decimals(4))
        .on_hover_text(crate::tl!("Text height"))
        .accessible_name(crate::tl!("Text height"))
        .changed()
}

/// The MTEXT Diameter button. U+2300 is absent from every bundled face (including the
/// monochrome and emoji fallbacks) and the web build has no system fonts, so the sign is painted
/// rather than shaped from text. The semantic button name keeps the glyph-only control
/// discoverable to accessibility tools.
fn diameter_button(ui: &mut egui::Ui) -> bool {
    let min_size = vec2(22.0, ui.spacing().interact_size.y);
    let resp = ui.add(egui::Button::new(" ").min_size(min_size)).on_hover_text(crate::tl!("Diameter"));
    let color = if resp.enabled() { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
    let stroke = Stroke::new(1.4, color);
    let center = resp.rect.center();
    let radius = resp.rect.height() * 0.3;
    let diagonal = radius * std::f32::consts::FRAC_1_SQRT_2;
    let painter = ui.painter();
    painter.circle_stroke(center, radius, stroke);
    painter.line_segment([center + vec2(-diagonal, diagonal), center + vec2(diagonal, -diagonal)], stroke);
    // Name the node directly as well as through `WidgetInfo`: on a clicked frame `widget_info`
    // emits an output event and does not update the AccessKit node, which would leave the
    // glyph-only button unnamed for that frame.
    let resp = resp.accessible_name(crate::tl!("Diameter"));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, resp.enabled(), crate::tl!("Diameter")));
    resp.clicked()
}

/// Insert `s` at the caret (over the selection).
fn insert(st: &mut State, s: &str) {
    let (a, b) = (st.sel.0.min(st.sel.1), st.sel.0.max(st.sel.1));
    let chars: Vec<char> = st.fmt.text().chars().collect();
    let new: String = chars.iter().take(a).chain(s.chars().collect::<Vec<_>>().iter()).chain(chars.iter().skip(b)).collect();
    if st.fmt.set_text(&new, &st.typing.clone()) {
        let at = a + s.chars().count();
        st.sel = (at, at);
        st.typing_at = at;
        st.caret = Some(at);
    }
}

/// The ruler: `px` points per text height (`base_h` drawing units); paragraph indents and tab
/// stops are in drawing units, as `\p` codes are.
fn ruler(ui: &mut egui::Ui, st: &mut State, px: f32, width: f32, base_h: f64) {
    let t = Tokens::get();
    let range = st.sel.0.min(st.sel.1)..st.sel.0.max(st.sel.1);
    let p = st.fmt.para(st.fmt.paragraph_of(range.start));
    let (rect, bg) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.control);
    let tick = |u: f64| rect.left() + (u as f32) * px;
    let x_of = |v: f64| tick(v / base_h);
    let units = (f64::from(width) / f64::from(px)).floor() as i32;
    for u in 0..=units.clamp(0, 400) {
        let x = tick(f64::from(u));
        let major = u % 5 == 0;
        painter.line_segment([pos2(x, rect.bottom() - if major { 7.0 } else { 3.0 }), pos2(x, rect.bottom())], Stroke::new(1.0, t.text_faint));
        if major && u > 0 {
            painter.text(pos2(x + 2.0, rect.top() + 1.0), Align2::LEFT_TOP, u.to_string(), FontId::proportional(8.0), t.text_faint);
        }
    }
    let to_units = |x: f32| ((f64::from(x - rect.left()) / f64::from(px) / SNAP).round() * SNAP).clamp(0.0, 400.0) * base_h;
    // Tab stops: an L at the stop; a right-click removes one.
    for (pos, _kind) in &p.tabs {
        let x = x_of(*pos);
        painter.add(Shape::line(
            vec![pos2(x, rect.bottom() - 9.0), pos2(x, rect.bottom() - 2.0), pos2(x + 4.0, rect.bottom() - 2.0)],
            Stroke::new(1.5, t.accent),
        ));
    }
    let hover = bg.hover_pos();
    // Indent markers: the first line's above, the left indent's below.
    let first_abs = p.left + p.first;
    let mut drag = None;
    for (k, (u, up)) in [(first_abs, false), (p.left, true)].into_iter().enumerate() {
        let x = x_of(u);
        let y = if up { rect.bottom() - 1.0 } else { rect.top() + 1.0 };
        let dir = if up { -1.0 } else { 1.0 };
        let hit = Rect::from_center_size(pos2(x, y + dir * 4.0), vec2(10.0, 10.0));
        let r = ui.interact(hit, ui.scope_id().with(("mtext_indent", k)), Sense::drag());
        let col = if r.hovered() || r.dragged() { t.accent } else { t.icon };
        painter.add(Shape::convex_polygon(vec![pos2(x - 4.0, y), pos2(x + 4.0, y), pos2(x, y + dir * 8.0)], col, Stroke::NONE));
        if r.dragged()
            && let Some(m) = r.interact_pointer_pos()
        {
            drag = Some((k, to_units(m.x)));
        }
    }
    if let Some((k, u)) = drag {
        if k == 0 {
            st.fmt.set_indents(range.clone(), u - p.left, p.left);
        } else {
            st.fmt.set_indents(range.clone(), p.first, u);
        }
    } else if bg.clicked()
        && let Some(m) = hover
    {
        st.fmt.add_tab(range.clone(), to_units(m.x), TabKind::Left);
    } else if bg.secondary_clicked()
        && let Some(m) = hover
    {
        st.fmt.remove_tab(range, to_units(m.x), 0.6 * base_h);
    }
    bg.on_hover_text(crate::tl!("Click the ruler to add a tab stop, right-click to remove one"));
}

/// MTEXT editor area with the formatted preview; restores a pending caret position before laying text out with `base_h`, `px`, `width` and the theme tokens.
fn text_box(ui: &mut egui::Ui, st: &mut State, base_h: f64, px: f32, width: f32, t: &Tokens) {
    let id = edit_id();
    if let Some(at) = st.caret.take() {
        let mut s = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        s.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(at))));
        s.store(ui.ctx(), id);
    }
    let fmt = st.fmt.clone();
    let default_color = t.text;
    let stack_fmt = st.fmt.clone();
    let mut layouter = move |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| -> Arc<egui::Galley> {
        let mut job = LayoutJob::default();
        job.wrap.max_width = wrap;
        let s = text.as_str();
        let mut run = String::new();
        let mut cur: Option<CharFmt> = None;
        let flush = |job: &mut LayoutJob, run: &mut String, f: &CharFmt| {
            if run.is_empty() {
                return;
            }
            let size = f.height.map_or(px, |h| (px * (h / base_h) as f32).clamp(6.0, 120.0));
            let color = run_color32(f.color, default_color);
            job.append(
                run,
                0.0,
                TextFormat {
                    font_id: FontId::proportional(size),
                    color,
                    italics: f.italic,
                    underline: if f.underline { Stroke::new(1.0, color) } else { Stroke::NONE },
                    // The editor has one weight of each font: bold is shown wider.
                    extra_letter_spacing: if f.bold { size * 0.06 } else { 0.0 },
                    ..TextFormat::default()
                },
            );
            run.clear();
        };
        for (i, c) in s.chars().enumerate() {
            let f = fmt.fmt_at(i);
            // A stacked fraction: its placeholder made invisible and as wide as the fraction,
            // which is painted over it.
            if let Some((top, _, bottom)) = fmt.stack_of(c) {
                if let Some(p) = &cur {
                    flush(&mut job, &mut run, p);
                }
                cur = None;
                let size = f.height.map_or(px, |h| (px * (h / base_h) as f32).clamp(6.0, 120.0));
                let small = FontId::proportional(size * STACK_SCALE);
                let width = ui.fonts_mut(|fs| stack_width(fs, &top, &bottom, &small, size));
                // The room goes before the (invisible) placeholder: the fraction ends where it starts.
                job.append(
                    &c.to_string(),
                    width,
                    TextFormat { font_id: FontId::proportional(size), color: Color32::TRANSPARENT, ..TextFormat::default() },
                );
                continue;
            }
            if cur.as_ref() != Some(&f) {
                if let Some(p) = &cur {
                    flush(&mut job, &mut run, p);
                }
                cur = Some(f);
            }
            run.push(c);
        }
        if let Some(p) = &cur {
            flush(&mut job, &mut run, p);
        }
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let mut buf = st.fmt.text().to_string();
    let out = egui::TextEdit::multiline(&mut buf)
        .id(id)
        .desired_width(width)
        .desired_rows(5)
        .margin(egui::Margin::symmetric(4, 4))
        .lock_focus(true)
        // Opaque: the text being edited (a table cell's) doesn't show through.
        .background_color(t.panel)
        .char_limit(cadcraft_engine::mtext_edit::MAX_CHARS)
        .layouter(&mut layouter)
        .show(ui);
    // Stacked fractions: upper text, a bar, lower text, in the room the layout left for them.
    let painter = ui.painter_at(out.response.rect);
    for (i, c) in buf.chars().enumerate() {
        let Some((top, sep, bottom)) = stack_fmt.stack_of(c) else { continue };
        let f = stack_fmt.fmt_at(i);
        let size = f.height.map_or(px, |h| (px * (h / base_h) as f32).clamp(6.0, 120.0));
        let color = f.color.map_or(default_color, color32);
        let small = FontId::proportional(size * STACK_SCALE);
        let (w, own) = ui.fonts_mut(|fs| {
            (stack_width(fs, &top, &bottom, &small, size), fs.layout_no_wrap(c.to_string(), FontId::proportional(size), Color32::WHITE).size().x)
        });
        // The fraction is the room laid out just before the placeholder glyph, which ends where
        // the next character starts.
        let a = out.galley.pos_from_cursor(CCursor::new(i)).translate(out.galley_pos.to_vec2());
        let b = out.galley.pos_from_cursor(CCursor::new(i + 1)).translate(out.galley_pos.to_vec2());
        let end = if (b.min.y - a.min.y).abs() < 1.0 { b.min.x - own } else { a.min.x + w };
        let (x0, x1) = (end - w, end);
        let mid = (a.min.y + a.max.y) / 2.0;
        let cx = (x0 + x1) / 2.0;
        painter.text(pos2(cx, mid - 1.0), Align2::CENTER_BOTTOM, &top, small.clone(), color);
        painter.text(pos2(cx, mid + 1.0), Align2::CENTER_TOP, &bottom, small, color);
        if sep != '^' {
            painter.line_segment([pos2(x0 + 1.0, mid), pos2(x1 - 1.0, mid)], Stroke::new(1.5, color));
        }
    }
    out.response.response.clone().accessible_name(crate::tl!("Text"));
    // On opening, and while the text is empty, the editor takes the focus; a field of the toolbar
    // the user clicked keeps it.
    let free = !crate::framework::widget_has_keyboard(ui.ctx());
    if !out.response.has_focus() && (!st.focused || (buf.is_empty() && st.fmt.is_empty() && free)) {
        out.response.request_focus();
    }
    st.focused = true;
    if out.response.changed() {
        let typing = st.typing.clone();
        st.fmt.set_text(&buf, &typing);
    }
    if let Some(r) = out.cursor_range {
        let (a, b) = (r.primary.index.0, r.secondary.index.0);
        st.sel = (a, b);
        if a == b {
            if out.response.changed() {
                st.typing_at = a;
            } else if a != st.typing_at {
                // The caret moved: typing continues the formatting of the character before it.
                st.typing = st.fmt.fmt_at(a.saturating_sub(1));
                st.typing_at = a;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_engine::Session;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    use crate::Services;

    #[test]
    fn a_bylayer_run_shows_in_the_text_colour() {
        let text = Color32::from_rgb(0x1d, 0x23, 0x2b);
        assert_eq!(run_color32(Some(MTextColor::Aci(256)), text), run_color32(None, text));
        assert_ne!(run_color32(Some(MTextColor::Aci(1)), text), text);
    }

    /// The RGB picker starts from the swatch's colour: the text colour for a ByLayer or uncoloured run, not white.
    #[test]
    fn the_rgb_picker_starts_from_the_runs_shown_colour() {
        let text = Color32::from_rgb(0x1d, 0x23, 0x2b);
        assert_eq!(picker_rgb(Some(MTextColor::Aci(256)), text), [0x1d, 0x23, 0x2b]);
        assert_eq!(picker_rgb(None, text), [0x1d, 0x23, 0x2b]);
        assert_eq!(picker_rgb(Some(MTextColor::Rgb(0x10_20_30)), text), [0x10, 0x20, 0x30]);
    }

    /// The colour menu's ByLayer button writes `\C256;`, so the run takes the layer's colour, not the object's.
    #[test]
    fn the_bylayer_button_writes_aci_256() {
        let state = State {
            fmt: Formatted::from_contents(r"{\C5;A}B"),
            typing: CharFmt::default(),
            typing_at: 0,
            top: 70.0,
            sel: (0, 1),
            caret: None,
            focused: true,
            target: None,
        };
        let mut harness = Harness::builder().with_size(vec2(1100.0, 300.0)).build_ui_state(|ui, state| toolbar(ui, state, 2.5), state);
        harness.run();
        harness.get_by_role_and_label(Role::Button, "Text color").click();
        harness.run();
        harness.get_by_role_and_label(Role::Button, "ByLayer").click();
        harness.run();
        assert_eq!(harness.state().fmt.fmt_at(0).color, Some(MTextColor::Aci(256)));
        assert!(harness.state().fmt.to_contents().contains(r"\C256;"), "{}", harness.state().fmt.to_contents());
    }

    /// The colour menu's Object color button clears a run's inline colour, so it follows the object's colour again. There is no ByBlock button: no inline colour is not ByBlock.
    #[test]
    fn the_object_color_button_clears_the_inline_colour() {
        let state = State {
            fmt: Formatted::from_contents(r"{\C1;A}B"),
            typing: CharFmt::default(),
            typing_at: 0,
            top: 70.0,
            sel: (0, 1),
            caret: None,
            focused: true,
            target: None,
        };
        let mut harness = Harness::builder().with_size(vec2(1100.0, 300.0)).build_ui_state(|ui, state| toolbar(ui, state, 2.5), state);
        harness.run();
        harness.get_by_role_and_label(Role::Button, "Text color").click();
        harness.run();
        assert!(harness.query_by_label("ByBlock").is_none(), "no ByBlock button");
        harness.get_by_role_and_label(Role::Button, "Object color").click();
        harness.run();
        assert_eq!(harness.state().fmt.fmt_at(0).color, None);
        assert!(!harness.state().fmt.to_contents().contains(r"\C"), "{}", harness.state().fmt.to_contents());
    }

    /// Clicking Diameter inserts U+2300 into both the formatted text and `to_contents()`, selects it, and leaves no unnamed widget.
    #[test]
    fn diameter_insertion_keeps_real_text_and_renders_without_optional_fonts() {
        let state = State {
            fmt: Formatted::default(),
            typing: CharFmt::default(),
            typing_at: 0,
            top: 70.0,
            sel: (0, 0),
            caret: None,
            focused: false,
            target: None,
        };
        let mut harness = Harness::builder().with_size(vec2(1100.0, 300.0)).with_context_setup(install_diameter_glyph).build_ui_state(
            |ui, state| {
                toolbar(ui, state, 2.5);
                text_box(ui, state, 2.5, 20.0, 1000.0, &Tokens::get());
            },
            state,
        );
        harness.run();
        harness.get_by_role_and_label(Role::Button, "Diameter").click();
        harness.run();
        assert_eq!(harness.state().fmt.text(), "⌀");
        assert_eq!(harness.state().fmt.to_contents(), "⌀");
        assert_eq!(harness.state().sel, (1, 1));
        assert!(harness.unnamed_widgets().is_empty());
    }

    /// With the text empty, a click on the height field keeps the focus there; the editor doesn't
    /// take it back.
    #[test]
    fn an_empty_editor_leaves_the_focus_on_the_height_field() {
        let state = State {
            fmt: Formatted::default(),
            typing: CharFmt::default(),
            typing_at: 0,
            top: 70.0,
            sel: (0, 0),
            caret: None,
            focused: false,
            target: None,
        };
        let mut harness = Harness::builder().with_size(vec2(1100.0, 300.0)).build_ui_state(
            |ui, state| {
                toolbar(ui, state, 2.5);
                text_box(ui, state, 2.5, 20.0, 1000.0, &Tokens::get());
            },
            state,
        );
        harness.run();
        assert!(harness.ctx.memory(|m| m.has_focus(edit_id())), "the editor opens with the focus");
        harness.get_by_role_and_label(Role::SpinButton, "Text height").click();
        harness.run();
        harness.run();
        assert!(!harness.ctx.memory(|m| m.has_focus(edit_id())), "the height field keeps the focus");
    }

    /// The ten toolbar controls listed in the test are found by semantic name under the harness's default bundled fonts, and no toolbar widget is unnamed.
    #[test]
    fn the_whole_toolbar_uses_bundled_glyphs_and_names_its_controls() {
        let mut state = State {
            fmt: Formatted::default(),
            typing: CharFmt::default(),
            typing_at: 0,
            top: 70.0,
            sel: (0, 0),
            caret: None,
            focused: false,
            target: None,
        };
        let mut harness = Harness::builder().with_size(vec2(1100.0, 120.0)).build_ui(move |ui| toolbar(ui, &mut state, 2.5));
        harness.run();
        for name in ["Left", "Center", "Right", "Justify", "Bulleted list", "Numbered list", "Insert tab", "Diameter", "Text color", "Font"] {
            assert!(harness.query_by_label(name).is_some(), "missing semantic control {name}");
        }
        assert!(harness.unnamed_widgets().is_empty(), "unnamed controls: {:?}", harness.unnamed_widgets());
    }

    /// Strict bundled-font and accessibility regression for the glyph-only Diameter button: the
    /// test context uses egui's bundled faces only (no `theme::install_fonts` system prepend),
    /// and the harness panics on a missing glyph by default. The sign must be painted, not
    /// shaped from U+2300.
    #[test]
    fn diameter_button_is_painted_and_named_under_bundled_fonts() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Panic);
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(120.0, 60.0))), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| {
            diameter_button(ui);
        });
        out.textures_delta.clear();
        let mut text = String::new();
        let (mut circle, mut slash) = (false, false);
        for shape in &out.shapes {
            match &shape.shape {
                Shape::Circle(_) => circle = true,
                Shape::LineSegment { .. } => slash = true,
                Shape::Text(t) => text.push_str(&t.galley.job.text),
                _ => {}
            }
        }
        assert!(circle, "the diameter sign's circle is painted");
        assert!(slash, "the diameter sign's slash is painted");
        assert!(!text.contains('\u{2300}'), "U+2300 must not be shaped from a font: {text:?}");

        let mut harness = Harness::builder().with_size(vec2(240.0, 80.0)).build_ui(|ui| {
            diameter_button(ui);
        });
        harness.run();
        let button = harness.get_by_label("Diameter");
        assert_eq!(button.accesskit_node().role(), Role::Button);
        assert!(harness.unnamed_widgets().is_empty(), "unnamed controls: {:?}", harness.unnamed_widgets());
    }

    /// The height DragValue has no visible caption, so its AccessKit label must be set explicitly.
    /// Bundled fonts only: no system face can mask a missing glyph in the harness.
    #[test]
    fn height_field_is_named_for_accessibility_under_bundled_fonts() {
        let mut harness = Harness::builder().with_size(vec2(360.0, 80.0)).build_ui(|ui| {
            let mut height = 2.5;
            height_field(ui, &mut height, 2.5);
        });
        harness.run();
        let field = harness.get_by_role_and_label(Role::SpinButton, "Text height");
        assert_eq!(field.accesskit_node().label().as_deref(), Some("Text height"));
        assert!(harness.unnamed_widgets().is_empty(), "unnamed controls: {:?}", harness.unnamed_widgets());
    }

    #[test]
    fn the_fraction_row_follows_the_caret() {
        let fmt = Formatted::from_contents("Круг \\SВ20/45; кг");
        let mut st = State { fmt, typing: CharFmt::default(), typing_at: 0, top: 0.0, sel: (0, 0), caret: None, focused: false, target: None };
        assert_eq!(fraction_at(&st), None);
        for (sel, want) in [((5, 5), Some(5)), ((6, 6), Some(5)), ((5, 6), Some(5)), ((7, 7), None), ((4, 7), None)] {
            st.sel = sel;
            assert_eq!(fraction_at(&st), want, "{sel:?}");
        }
    }

    #[test]
    fn editor_opens_only_for_mtext_text_entry_and_finishes_with_formatted_contents() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), Services::default());
        let frame = |app: &mut CadApp| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0))), ..Default::default() };
            for _ in 0..2 {
                let mut out = ctx.run_ui(input.clone(), |ui| show(app, ui.ctx()));
                out.textures_delta.clear();
            }
        };
        frame(&mut app);
        assert!(ctx.data_mut(|d| d.get_temp::<State>(state_id())).is_none());
        app.start("mtext");
        assert!(app.session.editing_mtext().is_none(), "no box yet");
        app.session.input(cadcraft_engine::Input::Point(cadcraft_geom::Vec2::new(1.0, 1.0))).unwrap();
        app.session.input(cadcraft_engine::Input::Point(cadcraft_geom::Vec2::new(6.0, 0.0))).unwrap();
        let m = app.session.editing_mtext().expect("box known");
        assert!((m.width - 5.0).abs() < 1e-9, "{}", m.width);
        frame(&mut app);
        let mut st = ctx.data_mut(|d| d.get_temp::<State>(state_id())).expect("editor open");
        st.fmt.set_text("hello", &CharFmt::default());
        st.fmt.toggle(0..5, Flag::Bold);
        let contents = st.fmt.to_contents();
        app.session.input(cadcraft_engine::Input::Text(contents.clone())).unwrap();
        app.session.input(cadcraft_engine::Input::Enter).unwrap();
        let d = app.session.doc().unwrap();
        let found = d.model.iter().any(|e| matches!(&e.kind, cadcraft_engine::doc::EntityKind::MText(m) if m.contents == contents));
        assert!(found, "{contents}");
    }

    /// #842: TEXTEDIT on an existing MTEXT (what a double-click starts) opens it in the editor
    /// with its text and formats; finishing writes the edited contents back to that MTEXT.
    /// TEXTEDIT moving on to another MTEXT between two frames (Enter keeps the first, a point picks
    /// the next) opens the next one with its own text, never the first one's.
    #[test]
    fn textedit_on_the_next_mtext_does_not_keep_the_first_ones_text() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), Services::default());
        let frame = |app: &mut CadApp| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0))), ..Default::default() };
            for _ in 0..2 {
                let mut out = ctx.run_ui(input.clone(), |ui| show(app, ui.ctx()));
                out.textures_delta.clear();
            }
        };
        app.run("mtext", serde_json::json!({ "at": [0, 20], "text": "first one", "height": 2.5, "width": 20 })).unwrap();
        app.run("mtext", serde_json::json!({ "at": [0, 60], "text": "second one", "height": 2.5, "width": 20 })).unwrap();
        app.start("textedit");
        app.session.input(cadcraft_engine::Input::Point(cadcraft_geom::Vec2::new(1.0, 19.0))).unwrap();
        frame(&mut app);
        assert_eq!(ctx.data_mut(|d| d.get_temp::<State>(state_id())).expect("editor open").fmt.text(), "first one");
        // Both inputs between two frames: the first MTEXT kept as it is, then the second picked.
        app.session.input(cadcraft_engine::Input::Enter).unwrap();
        app.session.input(cadcraft_engine::Input::Point(cadcraft_geom::Vec2::new(1.0, 59.0))).unwrap();
        assert!(app.session.editing_mtext().is_some_and(|m| m.contents.contains("second")), "TEXTEDIT is on the second MTEXT");
        frame(&mut app);
        assert_eq!(ctx.data_mut(|d| d.get_temp::<State>(state_id())).expect("editor open").fmt.text(), "second one");
    }

    #[test]
    fn textedit_opens_an_existing_mtext_with_its_contents() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), Services::default());
        let frame = |app: &mut CadApp| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0))), ..Default::default() };
            for _ in 0..2 {
                let mut out = ctx.run_ui(input.clone(), |ui| show(app, ui.ctx()));
                out.textures_delta.clear();
            }
        };
        app.run("mtext", serde_json::json!({ "at": [0, 20], "text": "{\\fArial|b1;first}\\Psecond", "height": 2.5, "width": 20 })).unwrap();
        let h = app.session.doc().unwrap().model.last().unwrap().handle;
        app.start("textedit");
        let at = cadcraft_geom::Vec2::new(1.0, 19.0);
        app.session.input(cadcraft_engine::Input::Point(at)).unwrap();
        let m = app.session.editing_mtext().expect("an MTEXT to edit");
        assert!(m.contents.contains("second"), "{}", m.contents);
        frame(&mut app);
        let st = ctx.data_mut(|d| d.get_temp::<State>(state_id())).expect("editor open");
        assert_eq!(st.fmt.text(), "first\nsecond");
        assert!(st.fmt.fmt_at(0).bold && !st.fmt.fmt_at(7).bold, "formats kept");
        let mut st = st;
        st.fmt.set_text("first\nsecond\nthird", &CharFmt::default());
        app.session.input(cadcraft_engine::Input::Text(st.fmt.to_contents())).unwrap();
        frame(&mut app);
        assert!(ctx.data_mut(|d| d.get_temp::<State>(state_id())).is_none(), "editor closed");
        match &app.session.doc().unwrap().entity(h).unwrap().kind {
            cadcraft_engine::doc::EntityKind::MText(m) => assert!(m.contents.contains("third") && m.contents.contains("b1"), "{}", m.contents),
            _ => panic!(),
        }
    }

    /// A multileader's text with a relative height code (`\H2x;`) opens in the editor at twice
    /// its text height, so saving it back keeps the bigger letters.
    #[test]
    fn a_relative_height_in_a_multileaders_text_is_kept() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), Services::default());
        let frame = |app: &mut CadApp| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0))), ..Default::default() };
            for _ in 0..2 {
                let mut out = ctx.run_ui(input.clone(), |ui| show(app, ui.ctx()));
                out.textures_delta.clear();
            }
        };
        app.run("mleader", serde_json::json!({ "points": [[16, -10], [20, -5]], "text": "{\\H2x;big} small" })).unwrap();
        let (at, height) = app
            .session
            .doc()
            .unwrap()
            .model
            .iter()
            .find_map(|e| {
                if let cadcraft_engine::doc::EntityKind::MLeader(m) = &e.kind { m.text.as_ref().map(|t| (t.insert.xy(), t.height)) } else { None }
            })
            .unwrap();
        app.start("textedit");
        app.session.input(cadcraft_engine::Input::Point(at + cadcraft_geom::Vec2::new(0.5, -0.05))).unwrap();
        assert!(app.session.editing_mtext().is_some(), "the multileader's text is being edited");
        frame(&mut app);
        let st = ctx.data_mut(|d| d.get_temp::<State>(state_id())).expect("editor open");
        assert_eq!(st.fmt.text(), "big small");
        let big = st.fmt.fmt_at(0).height.expect("the relative height is kept");
        assert!((big - 2.0 * height).abs() < 1e-9, "{big} for a {height} text");
        assert_eq!(st.fmt.fmt_at(5).height, None, "the rest keeps the text's height");
    }

    /// A Thai MTEXT, which the canvas draws from a Thai fallback font, opens in the editor in
    /// letters, not boxes: the app's interface fonts take the face drawing text takes for a
    /// character they lack. Both interface families do, so Thai typed at the command line or in a
    /// layer name (proportional) and a FIND result (monospace) are letters too (#2949). Runs where
    /// a Thai face is found (CI embeds craft-fonts' Noto Sans Thai).
    #[test]
    fn thai_text_opens_in_the_editor_without_boxes() {
        let thai = "แบบขยายผนังห้องน้ำ ชั้นที่ ๒";
        let letters: Vec<char> = thai.chars().filter(|c| !c.is_whitespace()).collect();
        if letters.iter().any(|c| cadcraft_fonts::ttf::fallback_for(*c).is_none()) {
            return;
        }
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), Services::default());
        app.run("mtext", serde_json::json!({ "at": [0, 20], "text": thai, "height": 2.5, "width": 40 })).unwrap();
        app.start("textedit");
        app.session.input(cadcraft_engine::Input::Point(cadcraft_geom::Vec2::new(1.0, 19.0))).unwrap();
        // Real app frames: the fonts are the ones the app installs.
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0))), ..Default::default() };
        for _ in 0..2 {
            let mut out = ctx.run_ui(input.clone(), |ui| {
                app.logic(ui.ctx());
                app.ui(ui);
            });
            out.textures_delta.clear();
        }
        assert_eq!(ctx.data_mut(|d| d.get_temp::<State>(state_id())).expect("editor open").fmt.text(), thai);
        let mut missing = Vec::new();
        ctx.fonts_mut(|f| {
            for font in [FontId::proportional(MIN_PX), FontId::monospace(MIN_PX)] {
                missing.extend(letters.iter().filter(|c| !f.has_glyph(&font, **c)).map(|c| format!("{:?} {c}", font.family)));
            }
        });
        assert!(missing.is_empty(), "drawn as boxes: {missing:?}");
    }
}
