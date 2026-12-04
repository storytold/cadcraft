use super::widgets::draw_lock;
use super::{CadApp, Pos2, Rect, Shape, Stroke, Tokens, Vec2, pos2, vec2};

/// The Dynamic Input tooltip beside the cursor, styled like the command line. At a point prompt
/// it shows the pair of value boxes, a view of the command-line text (see [`crate::dyninput`]);
/// otherwise the prompt with what is being typed, or the live distance and angle. With `fields`
/// (a distance prompt's field is on show, [`crate::grip_dyn`]) only the prompt and its options.
pub(super) fn dynamic_input(app: &mut CadApp, p: &egui::Painter, hover: Pos2, fields: bool) {
    app.cmd.option_rows.clear();
    // While the options menu is open the tooltip stays where it opened, so the menu can be reached.
    let at = match app.cmd.options {
        Some(_) => *app.cmd.options_anchor.get_or_insert(hover),
        None => {
            app.cmd.options_anchor = None;
            hover
        }
    };
    let Some(prompt) = app.session.current_prompt() else { return };
    // DYNPROMPT = 0: no prompt beside the cursor (the value boxes stay).
    let show_prompt = app.session.settings.dynprompt;
    let options = show_prompt && !prompt.keywords.is_empty();
    // An angle about the base (a rotation grip): one angle box, as AutoCAD shows it.
    if !fields
        && prompt.angle
        && crate::cmdline::dyn_frame(app).is_some()
        && let Some(c) = app.canvas.cursor
    {
        let message = if show_prompt { crate::i18n::t(&prompt.message) } else { "" };
        let typed = !app.cmd.buffer.is_empty();
        let value = if typed { app.cmd.buffer.clone() } else { app.session.live_value(c).unwrap_or_default() };
        let r = angle_box(p, at, message, &value, typed, options);
        options_menu(app, p, r, hover);
        return;
    }
    if !fields
        && let Some(f) = crate::cmdline::dyn_frame(app)
        && let Some(e) = crate::dyninput::parse(&app.cmd.buffer, &f)
        && let Some(c) = app.canvas.cursor
    {
        let message = if show_prompt { crate::i18n::t(&prompt.message) } else { "" };
        let r =
            dynamic_input_boxes(p, at, message, &f, &e, c, (app.cmd.first_active(), app.cmd.second_locked()), options, length_units(&app.session));
        options_menu(app, p, r, hover);
        return;
    }
    if !show_prompt {
        return;
    }
    let mut text = crate::i18n::t(&prompt.message).to_string();
    if fields {
        // The field shows the distance and what is typed.
    } else if !app.cmd.buffer.is_empty() {
        text = format!("{}: {}", crate::i18n::t(&prompt.message), app.cmd.buffer);
    } else if let (Some(base), Some(c)) = (prompt.base, app.canvas.cursor) {
        text = format!(
            "{}   {}  <  {}°",
            crate::i18n::t(&prompt.message),
            distance_text(&app.session, base.dist(c)),
            (base.angle_to(c).to_degrees() * 10.0).round() / 10.0
        );
    } else if let Some(c) = app.canvas.cursor {
        text = format!("{}   {}, {}", crate::i18n::t(&prompt.message), distance_text(&app.session, c.x), distance_text(&app.session, c.y));
    }
    let t = Tokens::get();
    let galley = p.layout_no_wrap(text, crate::theme::small(), t.text);
    let hint = if options { OPTIONS_HINT_W } else { 0.0 };
    let r = tooltip_frame(p, at, galley.size() + vec2(12.0 + hint, 8.0));
    p.galley(r.min + vec2(6.0, 4.0), galley, t.text);
    if options {
        options_hint(p, r);
    }
    options_menu(app, p, r, hover);
}

/// The drawing's length units: (LUNITS, LUPREC).
pub(crate) fn length_units(session: &cadcraft_engine::Session) -> (i64, i64) {
    session.doc().map(|d| (d.header.i64("LUNITS", 2), d.header.i64("LUPREC", 4))).unwrap_or((2, 4))
}

/// A distance in the drawing's length units.
fn distance_text(session: &cadcraft_engine::Session, v: f64) -> String {
    let (lu, lp) = length_units(session);
    cadcraft_engine::units::format_distance(v, lu, lp)
}

/// Room for the down-arrow sign that a prompt has options.
const OPTIONS_HINT_W: f32 = 14.0;

/// The down-arrow sign at the right end of the tooltip `r`: the prompt has options, and Down
/// Arrow lists them.
fn options_hint(p: &egui::Painter, r: Rect) {
    let t = Tokens::get();
    let c = pos2(r.right() - OPTIONS_HINT_W / 2.0 - 2.0, r.center().y + 1.0);
    p.add(Shape::convex_polygon(vec![pos2(c.x - 4.0, c.y - 2.5), pos2(c.x + 4.0, c.y - 2.5), pos2(c.x, c.y + 2.5)], t.text_dim, Stroke::NONE));
}

/// The options menu under the tooltip `r` (DYNPROMPT), or over it when there is more room above,
/// kept inside the drawing area on every side:
/// one row per keyword, the highlighted one marked; the rows are kept for clicks. A list taller
/// than that room shows the rows that fit inside the drawing area, with a scroll bar; the wheel
/// scrolls it while the pointer is on the menu (the canvas does not zoom then), and the arrow keys
/// keep the highlight in view. The whole menu is kept too, keyword-less, so a click on its scroll
/// bar or border neither closes it nor reaches the drawing.
fn options_menu(app: &mut CadApp, p: &egui::Painter, r: Rect, hover: Pos2) {
    let Some(mut menu) = app.cmd.options.clone() else { return };
    let t = Tokens::get();
    let font = crate::theme::small();
    let rows: Vec<_> = menu.keywords.iter().map(|k| p.layout_no_wrap(k.clone(), font.clone(), t.text)).collect();
    let row_h = rows.iter().map(|g| g.size().y).fold(12.0, f32::max) + 6.0;
    // The drawing area, above the command line: the menu stays inside it.
    let clip = p.clip_rect();
    let area = app.canvas.rect.map_or(clip, |c| c.intersect(clip));
    let rows_in = |room: f32| ((room - 4.0 - MENU_MARGIN) / row_h).floor().max(0.0) as usize;
    let (below, above) = (rows_in(area.bottom() - r.bottom() - 2.0), rows_in(r.top() - 2.0 - area.top()));
    // Below the tooltip when the list fits there or there is no more room above; at least one row.
    let up = below < menu.keywords.len() && above > below;
    let fit = (if up { above } else { below }).max(1);
    let first_draw = menu.fit == menu.keywords.len() && fit < menu.keywords.len();
    menu.set_fit(fit);
    if first_draw {
        menu.reveal();
    }
    let bar = if menu.scrolls() { SCROLL_BAR_W } else { 0.0 };
    let w = rows.iter().map(|g| g.size().x).fold(60.0, f32::max) + 28.0 + bar;
    let h = row_h * menu.fit as f32 + 4.0;
    let top = if up { r.top() - 2.0 - h } else { r.bottom() + 2.0 };
    // A drawing area too short even for one row: keep the menu's bottom on show.
    let top = top.min(area.bottom() - h).max(area.top().min(area.bottom() - h));
    // Under the tooltip's left edge, moved left as far as it takes to end inside the drawing area
    // (the tooltip sits to the right of the pointer, so near the right edge it would run off).
    let left = r.left().min(area.right() - w).max(area.left());
    let m = Rect::from_min_size(pos2(left, top), vec2(w, h));
    // The wheel over the menu scrolls it, a row per notch (or per row height of smooth scrolling).
    if menu.scrolls() && m.contains(hover) {
        let opts = p.ctx().options(|o| o.input_options);
        let wheel = p.ctx().input(|i| super::pick::wheel_zoom_points(&i.raw.events, &opts, h));
        if wheel != 0.0 {
            let rows = (wheel.abs() / row_h).round().max(1.0) as isize;
            menu.scroll(if wheel > 0.0 { -rows } else { rows });
        }
    }
    p.rect_filled(m, 3.0, t.cmd_bg);
    p.rect_stroke(m, 3.0, Stroke::new(1.0, t.cmd_border), egui::StrokeKind::Inside);
    let row_at = |i: usize| Rect::from_min_size(pos2(m.left() + 2.0, m.top() + 2.0 + row_h * i as f32), vec2(w - 4.0 - bar, row_h));
    let shown = menu.first..(menu.first + menu.fit).min(menu.keywords.len());
    // The row under the pointer is the highlighted one once the pointer moves: a menu opened (or
    // kept inside the drawing area) under a pointer at rest keeps the arrow keys' choice.
    let moved = menu.pointer.is_some_and(|was| was != hover);
    menu.pointer = Some(hover);
    if moved && let Some(i) = (0..shown.len()).find(|i| row_at(*i).contains(hover)) {
        menu.index = menu.first + i;
    }
    for (i, (g, k)) in rows.into_iter().zip(&menu.keywords).enumerate().skip(shown.start).take(shown.len()) {
        let row = row_at(i - shown.start);
        if i == menu.index {
            p.rect_filled(row, 2.0, t.cmd_keyword_hover);
            p.circle_filled(pos2(row.left() + 9.0, row.center().y), 2.5, t.accent);
        }
        p.galley(pos2(row.left() + 20.0, row.center().y - g.size().y / 2.0), g, t.text);
        app.cmd.option_rows.push((row, k.clone()));
    }
    if menu.scrolls() {
        // The bar: where the window is in the whole list.
        let n = menu.keywords.len() as f32;
        let track = Rect::from_min_max(pos2(m.right() - bar + 1.0, m.top() + 3.0), pos2(m.right() - 3.0, m.bottom() - 3.0));
        let thumb_h = (track.height() * menu.fit as f32 / n).max(8.0);
        let thumb_y = track.top() + (track.height() - thumb_h) * menu.first as f32 / (n - menu.fit as f32).max(1.0);
        p.rect_filled(track, 2.0, t.cmd_border);
        p.rect_filled(Rect::from_min_size(pos2(track.left(), thumb_y), vec2(track.width(), thumb_h)), 2.0, t.text_dim);
    }
    // The whole menu catches the pointer, bar and border included, so the wheel and clicks there
    // stay off the drawing; it has no keyword, so a click there picks none.
    app.cmd.option_rows.push((m, String::new()));
    app.cmd.options = Some(menu);
}

/// Room for the options menu's scroll bar.
const SCROLL_BAR_W: f32 = 8.0;
/// Room the options menu leaves between itself and the edge of the drawing area.
const MENU_MARGIN: f32 = 8.0;

/// The tooltip background, matching the command line bar; returns its rectangle.
fn tooltip_frame(p: &egui::Painter, at: Pos2, size: egui::Vec2) -> Rect {
    let t = Tokens::get();
    let r = Rect::from_min_size(at + vec2(18.0, -size.y - 14.0), size);
    p.rect_filled(r, 3.0, t.cmd_bg);
    p.rect_stroke(r, 3.0, Stroke::new(1.0, t.cmd_border), egui::StrokeKind::Inside);
    r
}

/// The Dynamic Input tooltip for an angle: the prompt and one box, holding what was typed (full
/// text colour, with the caret) or the live value (dimmed).
fn angle_box(p: &egui::Painter, at: Pos2, message: &str, value: &str, typed: bool, options: bool) -> Rect {
    let t = Tokens::get();
    let font = crate::theme::small();
    let msg = p.layout_no_wrap(message.to_owned(), font.clone(), t.text_dim);
    let val = p.layout_no_wrap(value.to_owned(), font, if typed { t.text } else { t.text_faint });
    let (pad, gap) = (6.0, 6.0);
    let box_h = msg.size().y + 6.0;
    let bw = (val.size().x + 10.0).max(48.0);
    let hint = if options { OPTIONS_HINT_W } else { 0.0 };
    let r = tooltip_frame(p, at, vec2(pad + msg.size().x + gap + bw + pad + hint, box_h + 2.0 * pad - 2.0));
    if options {
        options_hint(p, r);
    }
    let cy = r.center().y;
    let x = r.left() + pad;
    let msg_w = msg.size().x;
    p.galley(pos2(x, cy - msg.size().y / 2.0), msg, t.text_dim);
    let b = Rect::from_min_size(pos2(x + msg_w + gap, cy - box_h / 2.0), vec2(bw, box_h));
    p.rect_filled(b, 2.0, t.chrome_dark);
    p.rect_stroke(b, 2.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
    let vw = val.size().x;
    p.galley(pos2(b.left() + 5.0, cy - val.size().y / 2.0), val, t.text);
    if typed {
        let cx = b.left() + 6.0 + vw;
        p.line_segment([pos2(cx, b.top() + 3.0), pos2(cx, b.bottom() - 3.0)], Stroke::new(1.0, t.text));
    }
    r
}

/// The Dynamic Input value boxes: X and Y, or distance and angle. Typed values show in full
/// text colour, a locked value (a separator typed after it) gets a lock, the active box gets the
/// accent outline, and open boxes show the cursor's live value, dimmed. Values measured from the
/// last point are marked with `@`. `(first_active, second_locked)`: Tab wrapped around to the first
/// box, and Tab locked the second value.
#[allow(clippy::too_many_arguments)]
fn dynamic_input_boxes(
    p: &egui::Painter,
    at: Pos2,
    message: &str,
    f: &crate::dyninput::Frame,
    e: &crate::dyninput::Entry<'_>,
    cursor: Vec2,
    (first_active, second_locked): (bool, bool),
    options: bool,
    (lu, lp): (i64, i64),
) -> Rect {
    use crate::dyninput::Format;
    let t = Tokens::get();
    let font = crate::theme::small();
    let dist = |v: f64| cadcraft_engine::units::format_distance(v, lu, lp);
    let (live_first, live_second) = f.live(e.format, cursor);
    let live_second = match e.format {
        Format::Cartesian => dist(live_second),
        Format::Polar => format!("{}°", (live_second.to_degrees() * 10.0).round() / 10.0),
    };
    let (label_first, label_second) = match e.format {
        Format::Cartesian => ("X", "Y"),
        Format::Polar => ("", "<"),
    };
    // (label, text, typed, locked, active)
    let cells = [
        (
            label_first,
            if e.first.is_empty() { dist(live_first) } else { e.first.to_owned() },
            !e.first.is_empty(),
            e.first_locked().is_some(),
            !e.split || first_active,
        ),
        (
            label_second,
            if e.second.is_empty() { live_second } else { e.second.to_owned() },
            !e.second.is_empty(),
            second_locked,
            e.split && !first_active,
        ),
    ];

    let msg = p.layout_no_wrap(message.to_owned(), font.clone(), t.text_dim);
    let marker = p.layout_no_wrap(if f.relative() { "@".to_owned() } else { String::new() }, font.clone(), t.text_faint);
    let lock_w = 10.0;
    let laid: Vec<_> = cells
        .into_iter()
        .map(|(label, text, typed, locked, active)| {
            let label = p.layout_no_wrap(label.to_owned(), font.clone(), t.text_faint);
            let value = p.layout_no_wrap(text, font.clone(), if typed { t.text } else { t.text_faint });
            let w = (value.size().x + 10.0 + if locked { lock_w } else { 0.0 }).max(48.0);
            (label, value, w, locked, active)
        })
        .collect();

    // Measure, then draw.
    let pad = 6.0;
    let gap = 6.0;
    let box_h = msg.size().y + 6.0;
    let mut w = pad + msg.size().x + gap + marker.size().x;
    for (label, _, bw, _, _) in &laid {
        w += gap + label.size().x + 3.0 + bw;
    }
    let hint = if options { OPTIONS_HINT_W } else { 0.0 };
    let r = tooltip_frame(p, at, vec2(w + pad + hint, box_h + 2.0 * pad - 2.0));
    if options {
        options_hint(p, r);
    }
    let cy = r.center().y;
    let mut x = r.left() + pad;
    let (msg_w, msg_h) = (msg.size().x, msg.size().y);
    p.galley(pos2(x, cy - msg_h / 2.0), msg, t.text_dim);
    x += msg_w + gap;
    let mw = marker.size().x;
    p.galley(pos2(x, cy - marker.size().y / 2.0), marker, t.text_faint);
    x += mw;
    for (label, value, bw, locked, active) in laid {
        x += gap;
        let lw = label.size().x;
        p.galley(pos2(x, cy - label.size().y / 2.0), label, t.text_faint);
        x += lw + 3.0;
        let b = Rect::from_min_size(pos2(x, cy - box_h / 2.0), vec2(bw, box_h));
        p.rect_filled(b, 2.0, t.chrome_dark);
        let stroke = if active { Stroke::new(1.5, t.accent) } else { Stroke::new(1.0, t.border) };
        p.rect_stroke(b, 2.0, stroke, egui::StrokeKind::Inside);
        let vw = value.size().x;
        p.galley(pos2(b.left() + 5.0, cy - value.size().y / 2.0), value, t.text);
        if active {
            let cx = b.left() + 6.0 + vw;
            p.line_segment([pos2(cx, b.top() + 3.0), pos2(cx, b.bottom() - 3.0)], Stroke::new(1.0, t.text));
        }
        if locked {
            draw_lock(p, pos2(b.right() - lock_w / 2.0 - 3.0, cy), t.accent);
        }
        x += bw;
    }
    r
}
