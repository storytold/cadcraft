use egui::{Color32, Stroke};

use super::{CadApp, Handle, Input, Pos2, Rect, Xf, vec2};
use crate::theme::Tokens;

/// Grips on selected objects (when idle or editing grips), including GROUPDISPLAYMODE boxes.
pub(super) fn draw_selection_grips(app: &mut CadApp, painter: &egui::Painter, xf: &Xf, rect: Rect, hover_pos: Option<Pos2>, t: Tokens) {
    let sel = app.session.selection();
    let grip_edit = app.session.running.as_ref().is_some_and(|r| r.id == "grip");
    if (!grip_edit && (app.canvas.grip_editing || app.session.prompting())) || sel.is_empty() {
        app.canvas.hot_grips.clear();
    }
    if !grip_edit {
        app.canvas.dyn_hot = None;
    }
    app.canvas.grip_editing = grip_edit;
    if !(!app.session.prompting() || grip_edit) || !app.session.shows_grips(sel.len()) {
        return;
    }
    let Ok(st) = app.session.state() else { return };
    let gs = app.session.settings.gripsize as f32;
    let gdm = app.session.settings.groupdisplaymode;
    let mut grouped_members = std::collections::HashSet::new();
    if gdm > 0 && app.session.settings.pickstyle & 1 != 0 {
        for g in &st.doc.groups {
            if g.selectable && !g.members.is_empty() && g.members.iter().all(|h| sel.contains(h)) {
                let mut b = cadcraft_geom::Bounds2::EMPTY;
                for h in &g.members {
                    if let Some(e) = st.doc.entity(*h) {
                        grouped_members.insert(*h);
                        let eb = cadcraft_engine::doc::entity_bounds(&st.doc, e, 0);
                        b = b.union(&eb);
                    }
                }
                if !b.is_empty() {
                    let min_sp = xf.to_screen(b.min);
                    let max_sp = xf.to_screen(b.max);
                    let box_rect = Rect::from_two_pos(min_sp, max_sp).expand(4.0);
                    if rect.intersects(box_rect) {
                        painter.rect_stroke(
                            box_rect,
                            0.0,
                            Stroke::new(1.0, Color32::from_rgba_unmultiplied(0x80, 0x90, 0xb0, 0xb0)),
                            egui::StrokeKind::Middle,
                        );
                        let center_sp = xf.to_screen(b.center());
                        if rect.contains(center_sp) {
                            let cr = Rect::from_center_size(center_sp, egui::vec2(gs * 2.0, gs * 2.0));
                            let warm = hover_pos.is_some_and(|hp| cr.expand(2.0).contains(hp));
                            painter.rect_filled(cr, 0.0, if warm { Color32::from_rgb(0xff, 0x7f, 0x9f) } else { t.grip });
                            painter.rect_stroke(cr, 0.0, Stroke::new(1.0, Color32::from_rgb(0x10, 0x30, 0x80)), egui::StrokeKind::Middle);
                        }
                    }
                }
            }
        }
    }
    for h in sel.iter().take(200) {
        if gdm == 1 && grouped_members.contains(h) {
            continue;
        }
        if let Some(e) = st.doc.entity(*h)
            && st.shows(e)
        {
            let grips = cadcraft_engine::grips::shown_grips(&st.doc, e, st.anno_view());
            let count = grips.len();
            for (gi, g) in grips.into_iter().enumerate() {
                let sp = xf.to_screen(g);
                if rect.contains(sp) {
                    let r = grip_rect(&e.kind, count, gi, sp, gs);
                    let hot = app.canvas.hot_grips.contains(&(*h, gi));
                    let warm = !hot && hover_pos.is_some_and(|hp| r.expand(2.0).contains(hp));
                    painter.rect_filled(
                        r,
                        0.0,
                        if hot {
                            t.grip_hot
                        } else if warm {
                            Color32::from_rgb(0xff, 0x7f, 0x9f)
                        } else {
                            t.grip
                        },
                    );
                    painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_rgb(0x10, 0x30, 0x80)), egui::StrokeKind::Middle);
                }
            }
        }
    }
    crate::dyngrips::draw(app, painter, xf, rect, hover_pos);
    crate::clipgrips::draw(app, painter, xf, rect, hover_pos);
}

/// A click on grip `g` (idle): Shift+click makes it hot or cold again; a plain click starts
/// editing it, with the other hot grips when it is one of them.
pub(super) fn click_grip(app: &mut CadApp, g: (Handle, usize), shift: bool) {
    // A hot grip whose object was hidden since (a layer turned off, HIDEOBJECTS, a layer frozen
    // in the active viewport) is no longer painted, so it must not be stretched along with the
    // visible ones. Neither may one whose object left the selection.
    let Ok(st) = app.session.state() else { return };
    let sel = app.session.selection();
    app.canvas.hot_grips.retain(|(h, _)| sel.contains(h) && st.doc.entity(*h).is_some_and(|e| st.shows(e)));
    let hot = &mut app.canvas.hot_grips;
    if shift {
        match hot.iter().position(|x| *x == g) {
            Some(i) => {
                hot.remove(i);
            }
            None => hot.push(g),
        }
        return;
    }
    if !hot.contains(&g) {
        hot.clear();
    }
    hot.retain(|x| *x != g);
    hot.insert(0, g);
    let hs = hot.clone();
    if let Err(e) = app.session.start_grip_edit(&hs) {
        app.canvas.hot_grips.clear();
        app.session.echo(e.to_string());
    }
}

/// The multifunctional options of grip `g` (Add Vertex, Lengthen…; empty: Stretch only).
pub(super) fn grip_options(app: &CadApp, (h, i): (Handle, usize)) -> Vec<cadcraft_engine::grips::GripAction> {
    let Ok(st) = app.session.state() else { return Vec::new() };
    st.doc.entity(h).map(|e| cadcraft_engine::grips::grip_actions(&e.kind, i)).unwrap_or_default()
}

/// The menu of a multifunctional grip: Stretch and its options. A choice makes the grip hot and
/// runs the option at the grip prompt, as typing its keyword would.
pub(super) fn grip_menu(app: &mut CadApp, resp: &egui::Response) {
    let Some(g) = app.canvas.grip_menu else { return };
    let options = grip_options(app, g);
    let mut chosen = None;
    let open = crate::context_menu::popup(resp).show(|ui| chosen = grip_menu_items(ui, &options)).is_some();
    if !open || chosen.is_some() {
        app.canvas.grip_menu = None;
    }
    if let Some(choice) = chosen {
        choose_grip_option(app, g, choice);
    }
}

/// A grip menu belongs to the drawing it opened over. Handles are counted per drawing, so once
/// another drawing is active (Ctrl+Tab, a close) the same handle and grip index can name an object
/// there: both menus, the hover timer and an Esc's memory are dropped.
pub(super) fn drop_grip_menus_of_another_drawing(canvas: &mut super::CanvasState, drawing: &egui::Response, uid: u64) {
    if std::mem::replace(&mut canvas.grip_doc, uid) == uid {
        return;
    }
    (canvas.grip_tip, canvas.grip_rest, canvas.grip_dismissed) = (None, None, None);
    if canvas.grip_menu.take().is_some() {
        // The right-click menu's popup would stay up and show the drawing's shortcut menu.
        egui::Popup::close_id(&drawing.ctx, egui::Popup::default_response_id(drawing));
    }
}

/// How long the cursor rests on a multifunctional grip before its menu opens. AutoCAD documents
/// no value for it (GRIPMULTIFUNCTIONAL only turns the menu on); this is egui's tooltip delay.
const GRIP_MENU_DELAY: f64 = 0.5;

/// AutoCAD's hover grip menu: the idle cursor resting on a multifunctional grip opens the same
/// menu as a right-click on it; leaving both the grip and the menu closes it. Not while a button
/// is held (the grip is being dragged), a command or a selection window wants points, or another
/// grip menu is open.
pub(super) fn grip_hover_menu(app: &mut CadApp, ui: &egui::Ui, xf: &Xf, idle: bool, hover: Option<Pos2>) {
    let ctx = ui.ctx().clone();
    let id = egui::Id::unique("cc_grip_hover_menu");
    let (now, down) = ctx.input(|i| (i.time, i.pointer.any_down()));
    app.canvas.esc_taken = false;
    if app.canvas.grip_dismissed.is_some() && grip_at(app, xf, hover) != app.canvas.grip_dismissed {
        app.canvas.grip_dismissed = None;
    }
    // Hot grips are being collected, or another menu or popup is up: no menu then.
    let selection = app.session.selection();
    let quiet = !app.session.prompting()
        && !app.canvas.hot_grips.iter().any(|(h, _)| selection.contains(h))
        && app.canvas.grip_menu.is_none()
        && app.canvas.dyn_menu.is_none()
        && app.canvas.cycle.is_none()
        && !app.canvas.layout.active(&app.session)
        && !crate::framework::overlay_open(app, &ctx);
    if let Some(g) = app.canvas.grip_tip {
        // `idle` is false over the menu: it covers the canvas there.
        let on_menu = hover.and_then(|p| ctx.layer_id_at(p)).is_some_and(|l| l.id == id);
        // A button held anywhere else (the grip included: it may be dragged, or the view panned).
        if !quiet || (down && !on_menu) || grip_options(app, g).is_empty() || !(on_menu || grip_at(app, xf, hover) == Some(g)) {
            app.canvas.grip_tip = None;
        }
    }
    if let Some(g) = app.canvas.grip_tip
        && !crate::keys::recording(&ctx)
        && crate::framework::escape_pressed(&ctx)
    {
        app.canvas.grip_tip = None;
        app.canvas.grip_dismissed = Some(g);
        (app.canvas.esc_used, app.canvas.esc_taken) = (true, true);
    }
    let ready = idle && quiet && !down && app.session.pending_window.is_none();
    let under =
        if ready { grip_at(app, xf, hover).filter(|g| app.canvas.grip_dismissed != Some(*g) && !grip_options(app, *g).is_empty()) } else { None };
    app.canvas.grip_rest = match (app.canvas.grip_rest, under) {
        (Some((g, t)), Some(u)) if g == u => Some((g, t)),
        (_, u) => u.map(|u| (u, now)),
    };
    if app.canvas.grip_tip.is_none()
        && let Some((g, t)) = app.canvas.grip_rest
    {
        let wait = t + GRIP_MENU_DELAY - now;
        if wait <= 0.0 {
            app.canvas.grip_tip = Some(g);
        } else {
            ctx.request_repaint_after_secs(wait as f32);
        }
    }
    let Some(g) = app.canvas.grip_tip else { return };
    let gs = app.session.settings.gripsize as f32;
    // The box [`grip_at`] tests, so the pointer passes from the grip to the menu without a gap.
    let Some(grip_box) = app.session.state().ok().and_then(|st| {
        let e = st.doc.entity(g.0)?;
        let grips = cadcraft_engine::grips::shown_grips(&st.doc, e, st.anno_view());
        let at = *grips.get(g.1)?;
        Some(grip_rect(&e.kind, grips.len(), g.1, xf.to_screen(at), gs).expand(3.0))
    }) else {
        app.canvas.grip_tip = None;
        return;
    };
    let options = grip_options(app, g);
    let mut chosen = None;
    egui::Popup::new(id, ctx, grip_box, ui.layer_id())
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .style(egui::containers::menu::menu_style)
        .gap(0.0)
        .open(true)
        .show(|ui| chosen = grip_menu_items(ui, &options));
    if let Some(choice) = chosen {
        app.canvas.grip_tip = None;
        choose_grip_option(app, g, choice);
    }
}

/// The items of a grip menu; the choice: Stretch (`None`) or an option.
fn grip_menu_items(ui: &mut egui::Ui, options: &[cadcraft_engine::grips::GripAction]) -> Option<Option<cadcraft_engine::grips::GripAction>> {
    let mut chosen = None;
    let vertex = options.contains(&cadcraft_engine::grips::GripAction::RemoveVertex);
    if ui.button(crate::i18n::t(if vertex { "Stretch Vertex" } else { "Stretch" })).clicked() {
        chosen = Some(None);
        ui.close();
    }
    for a in options {
        if ui.button(crate::i18n::t(a.label())).clicked() {
            chosen = Some(Some(*a));
            ui.close();
        }
    }
    chosen
}

/// Make grip `g` hot and run `choice` at the grip prompt (`None`: plain Stretch).
fn choose_grip_option(app: &mut CadApp, g: (Handle, usize), choice: Option<cadcraft_engine::grips::GripAction>) {
    app.canvas.hot_grips = vec![g];
    let r = app.session.start_grip_edit(&[g]).and_then(|()| match choice {
        Some(a) => app.session.input(Input::Keyword(a.keyword().to_string())),
        None => Ok(()),
    });
    if let Err(e) = r {
        app.canvas.hot_grips.clear();
        app.session.echo(e.to_string());
    }
}

/// Polyline segment midpoint grips are rectangular; vertex grips remain square.
pub(super) fn grip_rect(kind: &cadcraft_doc::EntityKind, count: usize, index: usize, center: Pos2, size: f32) -> Rect {
    // The grip list interleaves vertices and available segment midpoints, then any remaining vertices.
    let midpoint = matches!(kind, cadcraft_doc::EntityKind::LwPolyline(p) if index % 2 == 1 && index / 2 < count.saturating_sub(p.vertices.len()));
    Rect::from_center_size(center, vec2(size * 2.0, if midpoint { size } else { size * 2.0 }))
}

/// The grip of a selected object under the cursor, if any: (object, grip index).
pub(super) fn grip_at(app: &CadApp, xf: &Xf, hover: Option<Pos2>) -> Option<(Handle, usize)> {
    let hp = hover?;
    let st = app.session.state().ok()?;
    let gs = app.session.settings.gripsize as f32;
    let sel = app.session.selection();
    if !app.session.shows_grips(sel.len()) {
        return None;
    }
    for h in sel.iter().take(200) {
        let e = st.doc.entity(*h)?;
        if !st.shows(e) || st.doc.layer(&e.common.layer).is_some_and(|l| l.locked) {
            continue;
        }
        let grips = cadcraft_engine::grips::shown_grips(&st.doc, e, st.anno_view());
        let count = grips.len();
        for (i, g) in grips.into_iter().enumerate() {
            let sp = xf.to_screen(g);
            if grip_rect(&e.kind, count, i, sp, gs).expand(3.0).contains(hp) {
                return Some((*h, i));
            }
        }
    }
    None
}
