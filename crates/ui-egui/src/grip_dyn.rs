//! Grip dimensional input at the cursor: while one grip is stretched, the dimensions it changes
//! ([`cadcraft_engine::grip_dims`]) show as value fields beside the object in place of the pointer
//! boxes. Typing goes into the active field; Tab locks a typed value and moves to the next field;
//! locked values hold the grip; Enter places it there (the GRIP command gets a plain point).
//!
//! The command-line text is the active field's text, so Backspace and Escape behave as usual;
//! text that isn't a value (a keyword such as `C` for Copy) goes to the command as typed.
//!
//! A prompt that asks for a distance from its base ([`cadcraft_engine::Prompt::distance`]: a
//! circle's radius, a polyline arc's) shows the same way, as one length field from the base, and
//! Enter sends the typed value to the command as a number.

use cadcraft_doc::Handle;
use cadcraft_engine::Input;
use cadcraft_engine::grip_dims::{GripDim, GripDimKind, grip_dims, hover_grip_dims, resolve};
use cadcraft_geom::Vec2;
use egui::{Color32, Pos2, Rect, Shape, Stroke, pos2, vec2};

use crate::CadApp;
use crate::theme::Tokens;

/// The fields' state for the grip being stretched.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GripDyn {
    /// The grip the fields belong to; another grip starts over.
    grip: Option<(Handle, usize)>,
    /// The base of the distance prompt the field belongs to; another one starts over.
    base: Option<Vec2>,
    /// The active field.
    pub active: usize,
    /// Locked fields: (field, value as typed).
    pub locked: Vec<(usize, String)>,
}

/// The base of the prompt on show when it asks for a distance from it (a circle's radius, a
/// polyline arc's): its one field is that distance.
fn distance_base(app: &CadApp) -> Option<Vec2> {
    crate::cmdline::dyn_frame(app).and_then(|_| app.session.current_prompt()).filter(|p| p.distance).and_then(|p| p.base)
}

/// The dimensions on show, after bringing the fields' state up to date with the prompt (empty when
/// no grip is stretched, no distance is asked for, or the value boxes aren't live).
pub fn dims(app: &mut CadApp) -> Vec<GripDim> {
    let grip = crate::cmdline::dyn_frame(app).and_then(|_| app.session.current_prompt()).and_then(|p| p.grip);
    let base = distance_base(app);
    let st = &mut app.canvas.grip_dyn;
    if st.grip != grip || st.base != base {
        *st = GripDyn { grip, base, ..GripDyn::default() };
    }
    if grip.is_none() {
        return base.map(|b| vec![GripDim { kind: GripDimKind::Length, anchor: b, original: 0.0 }]).unwrap_or_default();
    }
    let dims = grip_dims(&app.session);
    if app.canvas.grip_dyn.active >= dims.len() {
        app.canvas.grip_dyn.active = 0;
    }
    dims
}

/// The values that hold the grip: the locked ones, and the active field's typed value.
fn values(app: &CadApp, dims: &[GripDim]) -> Vec<(usize, f64)> {
    let st = &app.canvas.grip_dyn;
    let mut out: Vec<(usize, f64)> = st
        .locked
        .iter()
        .filter(|(i, _)| *i != st.active || app.cmd.buffer.trim().is_empty())
        .filter_map(|(i, t)| Some((*i, dims.get(*i)?.parse(&app.session, t)?)))
        .collect();
    if let Some(d) = dims.get(st.active)
        && let Some(v) = d.parse(&app.session, &app.cmd.buffer)
    {
        out.push((st.active, v));
    }
    out
}

/// The cursor held by the typed values, or `None` when nothing holds it.
pub fn constrain(app: &mut CadApp, p: Vec2) -> Option<Vec2> {
    let dims = dims(app);
    let vals = values(app, &dims);
    (!vals.is_empty()).then(|| resolve(&dims, &vals, p)).filter(|q| q.is_finite())
}

/// Tab: lock the active field's typed value and move to the next field. `false` when no grip
/// fields are on show (Tab does its usual thing).
pub fn tab(app: &mut CadApp) -> bool {
    let dims = dims(app);
    if dims.is_empty() {
        return false;
    }
    let st = &mut app.canvas.grip_dyn;
    let typed = app.cmd.buffer.trim().to_owned();
    if dims.get(st.active).and_then(|d| d.parse(&app.session, &typed)).is_some() {
        st.locked.retain(|(i, _)| *i != st.active);
        st.locked.push((st.active, typed));
        app.cmd.buffer.clear();
    }
    st.active = (st.active + 1) % dims.len();
    true
}

/// Enter: place the grip where the typed values put it. `false` when nothing was typed or the
/// text isn't a value (Enter or the text then go to the command as usual).
pub fn submit(app: &mut CadApp) -> bool {
    let dims = dims(app);
    if dims.is_empty() {
        return false;
    }
    let typed = app.cmd.buffer.trim();
    if !typed.is_empty() && dims.get(app.canvas.grip_dyn.active).and_then(|d| d.parse(&app.session, typed)).is_none() {
        return false;
    }
    // A distance prompt takes the value as typed (or as Tab locked it), so the command reads the
    // number itself: a negative arc radius, a radius of zero refused.
    if distance_base(app).is_some() {
        if typed.is_empty()
            && let Some((_, l)) = app.canvas.grip_dyn.locked.first()
        {
            app.cmd.buffer = l.clone();
        }
        app.canvas.grip_dyn = GripDyn::default();
        return false;
    }
    let vals = values(app, &dims);
    if vals.is_empty() {
        return false;
    }
    let cursor = app.canvas.cursor.unwrap_or(app.session.cursor);
    let p = resolve(&dims, &vals, cursor);
    app.cmd.buffer.clear();
    app.canvas.grip_dyn = GripDyn::default();
    if let Err(e) = app.session.input(Input::Point(p)) {
        app.session.echo(e.to_string());
    }
    true
}

fn format(kind: GripDimKind, v: f64, (lu, lp): (i64, i64)) -> String {
    if kind.is_angle() { format!("{}°", (v.to_degrees() * 10.0).round() / 10.0) } else { cadcraft_engine::units::format_distance(v, lu, lp) }
}

/// Draw the fields for the stretched grip at the cursor; `false` when there are none (the
/// pointer boxes show instead). `surface` is what the lines are drawn over (the model background,
/// or the sheet and the grey around it on a layout tab); each line takes the ink of what it is over.
pub(crate) fn draw(app: &mut CadApp, p: &egui::Painter, surface: crate::canvas::AidSurface) -> bool {
    let dims = dims(app);
    let (Some(xf), Some(c)) = (app.canvas.xf, app.canvas.cursor) else { return false };
    if dims.is_empty() {
        return false;
    }
    let t = Tokens::get();
    let font = crate::theme::small();
    let st = app.canvas.grip_dyn.clone();
    let cs = xf.to_screen(c);
    let units = crate::canvas::length_units(&app.session);
    let mut offset_rank = 0.0;
    for (i, d) in dims.iter().enumerate() {
        let a = xf.to_screen(d.anchor);
        let active = i == st.active;
        let locked = st.locked.iter().find(|(j, _)| *j == i).map(|(_, s)| s.as_str());
        let text = if active && !app.cmd.buffer.is_empty() {
            app.cmd.buffer.clone()
        } else if let Some(l) = locked {
            l.to_owned()
        } else {
            format(d.kind, d.value(c), units)
        };
        // Where the field sits: beside the measured length, or on the angle's arc.
        let at = if d.kind.is_angle() {
            // The change in angle on a wider arc than the angle itself.
            let wide = if d.kind == GripDimKind::AngleChange { 2.2 } else { 1.0 };
            let r = a.distance(cs).clamp(24.0, 70.0) * 0.6 * wide;
            let a0 = -(if d.kind == GripDimKind::AngleChange { d.original } else { 0.0 }) as f32;
            let a1 = -(d.anchor.angle_to(c)) as f32;
            let mut sweep = a1 - a0;
            while sweep > std::f32::consts::PI {
                sweep -= std::f32::consts::TAU;
            }
            while sweep < -std::f32::consts::PI {
                sweep += std::f32::consts::TAU;
            }
            let pts: Vec<Pos2> = (0..=24).map(|k| a + egui::Vec2::angled(a0 + sweep * k as f32 / 24.0) * r).collect();
            surface.paint(p, &t, |p, (ink, _)| {
                p.add(Shape::line(pts.clone(), Stroke::new(1.0, ink)));
            });
            a + egui::Vec2::angled(a0 + sweep / 2.0) * (r + 24.0)
        } else {
            offset_rank += 1.0;
            let along = cs - a;
            let n = if along.length() > 1e-3 { vec2(-along.y, along.x) / along.length() } else { vec2(0.0, -1.0) };
            // Each further length sits farther out and farther along, clear of the one before.
            let off = n * (24.0 * offset_rank);
            surface.paint(p, &t, |p, (ink, faint)| {
                p.line_segment([a + off, cs + off], Stroke::new(1.0, ink));
                p.line_segment([a + off * 0.2, a + off * 1.1], Stroke::new(1.0, faint));
                p.line_segment([cs + off * 0.2, cs + off * 1.1], Stroke::new(1.0, faint));
            });
            a + off + along * (0.25 + 0.25 * offset_rank.min(2.0))
        };
        let live = locked.is_none() && !(active && !app.cmd.buffer.is_empty());
        field(p, at, &text, &font, active, locked.is_some(), live);
    }
    true
}

/// How long the cursor rests on a grip before the lengths beside it show, in seconds.
const HOVER_DELAY: f64 = 0.5;

/// A cursor resting on a grip. Handles are counted per drawing, hence the drawing's uid.
#[derive(Clone, Copy, Debug)]
struct Rest {
    drawing: u64,
    grip: (Handle, usize),
    from: Pos2,
    /// Egui time, seconds.
    since: f64,
}

/// The lengths on show for the grip the idle cursor rests on.
#[derive(Clone, Debug, Default)]
pub(crate) struct GripHover {
    /// The grip under the cursor, where the cursor came to rest on it and when.
    rest: Option<Rest>,
    /// Each value as written and the box it is drawn in.
    pub(crate) shown: Vec<(String, Rect)>,
}

/// One length of the preview and where it goes.
struct Placed {
    kind: GripDimKind,
    text: String,
    /// The fixed end it is measured from, on screen.
    anchor: Pos2,
    rect: Rect,
    /// From the measured line to its dimension line.
    off: egui::Vec2,
}

/// The boxes of the lengths `dims` of grip `g`, with the grip on screen: those that have a clear
/// place in view. Empty when none has one, or the grip can't be found.
fn lengths_around(app: &CadApp, p: &egui::Painter, xf: &crate::canvas::Xf, g: (Handle, usize), dims: &[GripDim]) -> (Pos2, Vec<Placed>) {
    let Some(at) = app.session.state().ok().and_then(|st| {
        let e = st.doc.entity(g.0)?;
        cadcraft_engine::grips::shown_grips(&st.doc, e, st.anno_view()).get(g.1).copied()
    }) else {
        return (Pos2::ZERO, Vec::new());
    };
    let font = crate::theme::small();
    let units = crate::canvas::length_units(&app.session);
    let grip = xf.to_screen(at);
    // The grip's own box, and the room below it where its menu opens.
    let half = app.session.settings.gripsize as f32 + 3.0;
    let own = Rect::from_center_size(grip, egui::Vec2::splat(2.0 * half));
    let mut avoid = vec![own, Rect::from_min_size(own.left_bottom(), MENU_ROOM)];
    let mut placed = Vec::new();
    for d in dims {
        let text = format(d.kind, d.value(at), units);
        let size = field_size(p.layout_no_wrap(text.clone(), font.clone(), Tokens::get().text).size(), false);
        let anchor = xf.to_screen(d.anchor);
        // No clear place, no box: the grip and the room for its menu stay uncovered.
        let Some((rect, off)) = place(anchor, grip, size, &avoid, p.clip_rect()) else { continue };
        avoid.push(rect);
        placed.push(Placed { kind: d.kind, text, anchor, rect, off });
    }
    (grip, placed)
}

/// Show what a stretch of grip `under` (the one below the idle cursor) would change, once the
/// cursor has rested there: read only. `true` when the lengths take the details card's place:
/// on a grip with a length that has a place in view, during the wait and while it shows.
pub(crate) fn hover(app: &mut CadApp, ui: &egui::Ui, p: &egui::Painter, surface: crate::canvas::AidSurface, under: Option<(Handle, usize)>) -> bool {
    app.canvas.grip_hover.shown.clear();
    let dims = under.map(|(h, i)| hover_grip_dims(&app.session, h, i)).unwrap_or_default();
    let drawing = app.session.state().ok().map(|st| st.uid);
    let (Some(g), Some(xf), Some(drawing), false) = (under, app.canvas.xf, drawing, dims.is_empty()) else {
        app.canvas.grip_hover.rest = None;
        return false;
    };
    let (now, pointer) = ui.input(|i| (i.time, i.pointer.hover_pos().unwrap_or_default()));
    // Moving on the grip starts the wait again; once the lengths show, they stay while on it.
    let rest = match app.canvas.grip_hover.rest {
        Some(r) if r.drawing == drawing && r.grip == g && (now >= r.since + HOVER_DELAY || r.from.distance(pointer) <= crate::canvas::REST_SLOP) => r,
        _ => Rest { drawing, grip: g, from: pointer, since: now },
    };
    app.canvas.grip_hover.rest = Some(rest);
    // Placed before the wait, so that the card is held back only for a length that can show.
    let (grip, placed) = lengths_around(app, p, &xf, g, &dims);
    if placed.is_empty() {
        return false;
    }
    let wait = rest.since + HOVER_DELAY - now;
    if wait > 0.0 {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(wait));
        return true;
    }
    let t = Tokens::get();
    let font = crate::theme::small();
    let mut spoken = Vec::new();
    for Placed { kind, text, anchor: a, rect: r, off } in placed {
        surface.paint(p, &t, |p, (ink, faint)| {
            p.line_segment([a + off, grip + off], Stroke::new(1.0, ink));
            p.line_segment([a + off * 0.2, a + off * 1.1], Stroke::new(1.0, faint));
            p.line_segment([grip + off * 0.2, grip + off * 1.1], Stroke::new(1.0, faint));
        });
        field(p, r.center(), &text, &font, false, false, false);
        let name = if kind == GripDimKind::Radius { crate::tl!("Radius") } else { crate::tl!("Length") };
        spoken.push(format!("{name}: {text}"));
        app.canvas.grip_hover.shown.push((text, r));
    }
    // Painted, so give assistive technology the same text, announced politely when it appears.
    let spoken = spoken.join(", ");
    ui.ctx().accesskit_node_builder(egui::Id::unique("cadcraft-grip-hover-lengths"), |node| {
        node.set_role(egui::accesskit::Role::Tooltip);
        node.set_label(spoken);
        node.set_live(egui::accesskit::Live::Polite);
    });
    true
}

/// The room left free below a grip for its menu, in screen points.
const MENU_ROOM: egui::Vec2 = vec2(190.0, 100.0);

/// Where the box of the length from `a` to `g` goes, and the offset of its dimension line: beside
/// the line's middle, on the upper or left side first, clear of `avoid` and inside `clip`; farther
/// out when the line is short. `None` when no place tried in view is clear, or the box is wider or
/// taller than the view (a narrow tiled viewport), which would cut its value off.
fn place(a: Pos2, g: Pos2, size: egui::Vec2, avoid: &[Rect], clip: Rect) -> Option<(Rect, egui::Vec2)> {
    if size.x > clip.width() || size.y > clip.height() {
        return None;
    }
    let along = g - a;
    let mut n = if along.length() > 1e-3 { vec2(-along.y, along.x) / along.length() } else { vec2(0.0, -1.0) };
    if n.x > 1e-3 || (n.x.abs() <= 1e-3 && n.y > 0.0) {
        n = -n;
    }
    let at = |off: egui::Vec2, t: f32| Rect::from_center_size(a + along * t + off, size);
    // Zoomed in, the middle of the line can be far out of view: then near the grip's end.
    let near = (1.0 - 60.0 / along.length().max(1.0)).max(0.5);
    let places =
        || [18.0, 40.0, 70.0, 110.0, 160.0].into_iter().flat_map(|d| [n * d, -n * d]).flat_map(|off| [0.5, 0.25, near].map(|t| (at(off, t), off)));
    let clear = |r: Rect| !avoid.iter().any(|x| x.intersects(r));
    let inside = |r: Rect| Rect::from_min_size(r.min.min(clip.max - size).max(clip.min), size);
    // Over the grip, or over a box already there: a short line by the edge of the view can leave
    // no clear place beside it.
    let above = || avoid.iter().map(|x| inside(Rect::from_center_size(pos2(g.x, x.min.y - 2.0 - size.y / 2.0), size)));
    // A place wholly in view; else one pushed back into the view; else one above. Each must be
    // clear.
    places()
        .find(|(r, _)| clip.contains_rect(*r) && clear(*r))
        .or_else(|| places().map(|(r, off)| (inside(r), off)).find(|(r, _)| clear(*r)))
        .or_else(|| above().find(|r| clear(*r)).map(|r| (r, n * 18.0)))
}

/// The size of the field holding text of size `text`.
fn field_size(text: egui::Vec2, locked: bool) -> egui::Vec2 {
    let lock_w = if locked { 11.0 } else { 0.0 };
    vec2((text.x + 10.0 + lock_w).max(40.0), text.y + 6.0)
}

/// One value field centred on `at`.
fn field(p: &egui::Painter, at: Pos2, text: &str, font: &egui::FontId, active: bool, locked: bool, live: bool) {
    let t = Tokens::get();
    let g = p.layout_no_wrap(text.to_owned(), font.clone(), if live { t.text_faint } else { t.text });
    let r = Rect::from_center_size(at, field_size(g.size(), locked));
    p.rect_filled(r, 2.0, t.chrome_dark);
    p.rect_stroke(r, 2.0, if active { Stroke::new(1.5, t.accent) } else { Stroke::new(1.0, t.text_faint) }, egui::StrokeKind::Inside);
    let gw = g.size().x;
    p.galley(pos2(r.left() + 5.0, r.center().y - g.size().y / 2.0), g, t.text);
    if active {
        let x = r.left() + 6.0 + gw;
        p.line_segment([pos2(x, r.top() + 3.0), pos2(x, r.bottom() - 3.0)], Stroke::new(1.0, t.text));
    }
    if locked {
        padlock(p, pos2(r.right() - 7.0, r.center().y), t.accent);
    }
}

/// A small padlock, drawn in code.
fn padlock(p: &egui::Painter, c: Pos2, color: Color32) {
    p.rect_filled(Rect::from_center_size(c + vec2(0.0, 1.5), vec2(7.0, 5.0)), 1.0, color);
    p.add(Shape::line(
        vec![pos2(c.x - 2.0, c.y - 1.0), pos2(c.x - 2.0, c.y - 4.0), pos2(c.x + 2.0, c.y - 4.0), pos2(c.x + 2.0, c.y - 1.0)],
        Stroke::new(1.2, color),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::EntityKind;
    use egui::Event;

    fn run_frame(app: &mut CadApp, ctx: &egui::Context, events: Vec<Event>) {
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
    }

    fn key(key: egui::Key) -> Vec<Event> {
        let m = egui::Modifiers::NONE;
        vec![
            Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: m },
            Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: m },
        ]
    }

    fn line_end(app: &CadApp) -> Vec2 {
        app.session
            .doc()
            .ok()
            .and_then(|d| {
                d.model.iter().find_map(|e| match &e.kind {
                    EntityKind::Line(l) => Some(l.b.xy()),
                    _ => None,
                })
            })
            .unwrap_or(Vec2::new(f64::NAN, f64::NAN))
    }

    #[test]
    fn a_short_segment_by_the_left_edge_leaves_the_grip_clear() {
        let clip = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 700.0));
        let grip = egui::pos2(10.0, 350.0);
        let own = Rect::from_center_size(grip, egui::Vec2::splat(16.0));
        let avoid = [own, Rect::from_min_size(own.left_bottom(), MENU_ROOM)];
        let (r, _) = place(egui::pos2(10.0, 370.0), grip, vec2(40.0, 20.0), &avoid, clip).expect("a clear place");
        assert!(clip.contains_rect(r), "{r:?}");
        assert!(!avoid.iter().any(|x| x.intersects(r)), "{r:?}");
    }

    #[test]
    fn a_grip_in_the_corner_with_no_clear_place_gets_no_box() {
        let clip = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 700.0));
        let grip = egui::pos2(10.0, 5.0);
        let own = Rect::from_center_size(grip, egui::Vec2::splat(16.0));
        let avoid = [own, Rect::from_min_size(own.left_bottom(), MENU_ROOM)];
        assert_eq!(place(egui::pos2(10.0, 25.0), grip, vec2(40.0, 20.0), &avoid, clip), None);
    }

    /// A tiled viewport can be narrower than the field: its value would be cut off.
    #[test]
    fn a_view_narrower_or_lower_than_the_box_gets_no_box() {
        let size = vec2(40.0, 20.0);
        for view in [vec2(18.0, 700.0), vec2(1280.0, 18.0)] {
            let clip = Rect::from_min_size(Pos2::ZERO, view);
            let grip = clip.center();
            let own = Rect::from_center_size(grip, egui::Vec2::splat(16.0));
            let avoid = [own, Rect::from_min_size(own.left_bottom(), MENU_ROOM)];
            assert_eq!(place(grip - vec2(0.0, 200.0), grip, size, &avoid, clip), None, "{view:?}");
        }
        // Exactly as wide as the view still fits.
        let clip = Rect::from_min_size(Pos2::ZERO, vec2(size.x, 700.0));
        let grip = clip.center();
        let own = Rect::from_center_size(grip, egui::Vec2::splat(16.0));
        let (r, _) = place(grip - vec2(0.0, 200.0), grip, size, &[own], clip).expect("a clear place");
        assert!(clip.contains_rect(r), "{r:?}");
    }

    /// Zoomed in on a long segment, every place beside it is out of view; pushed back into the
    /// view, the box must still keep off the grip and the menu's room.
    #[test]
    fn a_box_pushed_into_view_keeps_off_the_grip() {
        let clip = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 600.0));
        let grip = egui::pos2(500.0, 10.0);
        let own = Rect::from_center_size(grip, egui::Vec2::splat(16.0));
        let avoid = [own, Rect::from_min_size(own.left_bottom(), MENU_ROOM)];
        let (r, _) = place(egui::pos2(500.0, -10_000.0), grip, vec2(40.0, 20.0), &avoid, clip).expect("a clear place");
        assert!(clip.contains_rect(r), "{r:?}");
        assert!(!avoid.iter().any(|x| x.intersects(r)), "{r:?}");
    }

    #[test]
    fn typed_length_tab_and_enter_place_the_grip_and_keywords_pass_through() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let r = app.session.execute("line", &serde_json::json!({"points": [[0, 0], [10, 0]]})).unwrap();
        let h = Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());
        let at = app.canvas.rect.map_or(pos2(700.0, 450.0), |r| r.center() + vec2(40.0, -30.0));
        run_frame(&mut app, &ctx, vec![Event::PointerMoved(at)]);
        app.session.start_grip_edit(&[(h, 2)]).unwrap();
        run_frame(&mut app, &ctx, vec![Event::PointerMoved(at)]);
        assert_eq!(dims(&mut app).len(), 2, "length and length change");

        // `20` Tab: the length locks and the next field is active; the grip sits on the circle.
        run_frame(&mut app, &ctx, vec![Event::Text("20".into())]);
        run_frame(&mut app, &ctx, key(egui::Key::Tab));
        assert_eq!(app.canvas.grip_dyn.locked, [(0, "20".to_owned())]);
        assert_eq!(app.canvas.grip_dyn.active, 1);
        assert!(app.cmd.buffer.is_empty());
        run_frame(&mut app, &ctx, vec![Event::PointerMoved(at + vec2(1.0, 0.0))]);
        let c = app.canvas.cursor.unwrap();
        assert!((c.len() - 20.0).abs() < 1e-9, "{c:?}");
        // Enter places it there.
        run_frame(&mut app, &ctx, key(egui::Key::Enter));
        assert!(app.session.running.is_none());
        let b = line_end(&app);
        assert!((b.len() - 20.0).abs() < 1e-9 && b.dist(c) < 1e-9, "{b:?} vs {c:?}");

        // A keyword goes to the command as typed: `C` is Copy, not a value.
        app.session.start_grip_edit(&[(h, 2)]).unwrap();
        run_frame(&mut app, &ctx, vec![Event::Text("c".into())]);
        run_frame(&mut app, &ctx, key(egui::Key::Enter));
        assert!(app.session.running.is_some());
        app.session.input(Input::Point(Vec2::new(10.0, 10.0))).unwrap();
        let lines = app.session.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count();
        assert_eq!(lines, 2, "Copy mode stretched a copy");
    }

    /// CIRCLE's radius prompt shows one distance field from the centre, not the pointer boxes
    /// (X/Y, or distance and angle), and a typed value is the radius (#1135).
    #[test]
    fn circle_radius_shows_one_distance_field_and_typed_value_is_the_radius() {
        for cartesian in [true, false] {
            let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
            app.session.settings.dynpi_cartesian = cartesian;
            // The UCS icon paints "X" and "Y" too: off (UCSICON, which the drawing keeps).
            app.run("ucsicon", serde_json::json!({"on": false})).unwrap();
            let ctx = egui::Context::default();
            crate::framework::install_headless(&ctx);
            crate::canvas::tests::painted_text(&mut app, &ctx, pos2(700.0, 450.0));
            let at = app.canvas.xf.unwrap().to_screen(Vec2::ZERO) + vec2(130.0, -70.0);
            let labels = |text: &str| text.lines().filter(|l| matches!(*l, "X" | "Y" | "<")).map(str::to_owned).collect::<Vec<_>>();

            app.session.cmdline("circle").unwrap();
            crate::canvas::tests::painted_text(&mut app, &ctx, at);
            let text = crate::canvas::tests::painted_text(&mut app, &ctx, at);
            assert_eq!(labels(&text), ["X", "Y"], "the centre is a point:\n{text}");

            app.session.input(Input::Point(Vec2::ZERO)).unwrap();
            crate::canvas::tests::painted_text(&mut app, &ctx, at);
            let text = crate::canvas::tests::painted_text(&mut app, &ctx, at);
            assert!(labels(&text).is_empty(), "pointer boxes at the radius prompt (DYNPIFORMAT {cartesian}):\n{text}");
            assert_eq!(dims(&mut app).len(), 1, "one distance field");
            let r = cadcraft_engine::units::format_distance(app.canvas.cursor.unwrap().len(), 2, 4);
            assert!(text.contains(&r), "no radius {r} in:\n{text}");
            assert!(text.contains("Specify radius of circle"), "{text}");

            run_frame(&mut app, &ctx, vec![Event::Text("25".into())]);
            run_frame(&mut app, &ctx, key(egui::Key::Enter));
            assert!(app.session.running.is_none());
            let radius = app.session.doc().unwrap().model.iter().find_map(|e| match &e.kind {
                EntityKind::Circle(ci) => Some(ci.radius),
                _ => None,
            });
            assert_eq!(radius, Some(25.0));
        }
    }

    /// RECTANG's other corner asks for X and Y whatever DYNPIFORMAT says, as the reference
    /// application does, so `40` Tab `30` Enter is a 40 by 30 rectangle, not 40 at 30 degrees.
    #[test]
    fn rectangle_corner_asks_for_x_and_y_in_either_format() {
        for cartesian in [false, true] {
            let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
            app.session.settings.dynpi_cartesian = cartesian;
            let ctx = egui::Context::default();
            crate::framework::install_headless(&ctx);
            crate::canvas::tests::painted_text(&mut app, &ctx, pos2(700.0, 450.0));
            let at = app.canvas.xf.unwrap().to_screen(Vec2::new(10.0, 20.0)) + vec2(130.0, -70.0);
            app.session.cmdline("rectang").unwrap();
            app.session.input(Input::Point(Vec2::new(10.0, 20.0))).unwrap();
            crate::canvas::tests::painted_text(&mut app, &ctx, at);
            crate::canvas::tests::painted_text(&mut app, &ctx, at);
            let frame = crate::cmdline::dyn_frame(&app).unwrap();
            assert_eq!(frame.default_format(), crate::dyninput::Format::Cartesian, "DYNPIFORMAT {cartesian}");

            run_frame(&mut app, &ctx, vec![Event::Text("40".into())]);
            run_frame(&mut app, &ctx, key(egui::Key::Tab));
            run_frame(&mut app, &ctx, vec![Event::Text("30".into())]);
            run_frame(&mut app, &ctx, key(egui::Key::Enter));
            assert!(app.session.running.is_none(), "DYNPIFORMAT {cartesian}");
            let bounds = app.session.doc().unwrap().model.iter().find_map(|e| match &e.kind {
                EntityKind::LwPolyline(pl) => {
                    let xs = pl.vertices.iter().map(|v| v.p.x);
                    let ys = pl.vertices.iter().map(|v| v.p.y);
                    Some((
                        xs.clone().fold(f64::MAX, f64::min),
                        ys.clone().fold(f64::MAX, f64::min),
                        xs.fold(f64::MIN, f64::max),
                        ys.fold(f64::MIN, f64::max),
                    ))
                }
                _ => None,
            });
            assert_eq!(bounds, Some((10.0, 20.0, 50.0, 50.0)), "DYNPIFORMAT {cartesian}");
        }
    }

    /// The grip's length fields read the drawing's length units (LUNITS/LUPREC) (#841).
    #[test]
    fn length_fields_follow_the_drawing_units() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.execute("units", &serde_json::json!({"lunits": 4, "luprec": 4})).unwrap();
        let r = app.session.execute("line", &serde_json::json!({"points": [[0, 0], [10, 0]]})).unwrap();
        let h = Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        crate::canvas::tests::painted_text(&mut app, &ctx, pos2(700.0, 450.0));
        let at = app.canvas.xf.unwrap().to_screen(Vec2::ZERO) + vec2(130.0, -70.0);
        app.session.start_grip_edit(&[(h, 2)]).unwrap();
        crate::canvas::tests::painted_text(&mut app, &ctx, at);
        let text = crate::canvas::tests::painted_text(&mut app, &ctx, at);
        let c = app.canvas.cursor.unwrap();
        let arch = |v: f64| cadcraft_engine::units::format_distance(v, 4, 4);
        assert!(arch(c.len()) != arch(c.x) && arch(c.len()) != arch(c.y), "{c:?}");
        assert!(text.contains(&arch(c.len())), "no {} in:\n{text}", arch(c.len()));
    }
}
