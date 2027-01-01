use craft::ui::contract::overlay::Anchor;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Trigger};
use craft::ui::menu::{Menu, MenuItem};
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
    // Under the other grips, which take a click where they overlap (a viewport tiny on screen).
    crate::vpgrips::draw(app, painter, xf, rect, hover_pos);
    let Ok(st) = app.session.state() else { return };
    let gs = app.session.settings.gripsize as f32;
    for g in boxed_groups(app, &st.doc, &sel) {
        let b = group_bounds(&st.doc, g);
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
    let hidden = hidden_members(app, &st.doc, &sel);
    for h in sel.iter().take(200) {
        if hidden.contains(h) {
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

/// Whether a grip of any kind is under the cursor: a click there is the grip's.
pub(super) fn on_a_grip(app: &mut CadApp, xf: &Xf, hover: Option<Pos2>) -> bool {
    crate::dyngrips::at(app, xf, hover).is_some()
        || crate::clipgrips::at(app, xf, hover).is_some()
        || crate::vpgrips::at(app, xf, hover).is_some()
        || grip_at(app, xf, hover).is_some()
}

/// The groups shown with a box and one grip of their own: the selectable groups selected whole,
/// while PICKSTYLE selects groups and GROUPDISPLAYMODE is not 0.
fn boxed_groups<'a>(app: &CadApp, doc: &'a cadcraft_doc::Drawing, sel: &[Handle]) -> Vec<&'a cadcraft_doc::Group> {
    if app.session.settings.groupdisplaymode == 0 || app.session.settings.pickstyle & 1 == 0 {
        return Vec::new();
    }
    doc.groups.iter().filter(|g| g.selectable && !g.members.is_empty() && g.members.iter().all(|h| sel.contains(h))).collect()
}

/// The bounds of a group's members, whose centre carries the group's grip.
fn group_bounds(doc: &cadcraft_doc::Drawing, g: &cadcraft_doc::Group) -> cadcraft_geom::Bounds2 {
    let mut b = cadcraft_geom::Bounds2::EMPTY;
    for h in &g.members {
        if let Some(e) = doc.entity(*h) {
            b = b.union(&cadcraft_engine::doc::entity_bounds(doc, e, 0));
        }
    }
    b
}

/// The objects whose own grips are not shown: GROUPDISPLAYMODE 1 leaves a boxed group only its
/// one grip.
fn hidden_members(app: &CadApp, doc: &cadcraft_doc::Drawing, sel: &[Handle]) -> std::collections::HashSet<Handle> {
    if app.session.settings.groupdisplaymode != 1 {
        return Default::default();
    }
    boxed_groups(app, doc, sel).into_iter().flat_map(|g| g.members.iter().copied()).collect()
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
pub(super) fn grip_menu(app: &mut CadApp, ui: &mut egui::Ui, resp: &egui::Response, opened: bool) {
    let Some(g) = app.canvas.grip_menu else { return };
    let options = grip_options(app, g);
    let state_id = egui::Id::unique("cc_grip_menu_epoch");
    let mut epoch = ui.data(|d| d.get_temp::<u64>(state_id)).unwrap_or(0);
    if opened {
        epoch = epoch.wrapping_add(1);
        ui.data_mut(|d| d.insert_temp(state_id, epoch));
    }
    let mut shown = true;
    let mut chosen: Option<Option<cadcraft_engine::grips::GripAction>> = None;
    let menu_id = egui::Id::unique(("cc_grip_menu", epoch));
    let ctx = ui.ctx().clone();
    if resp.has_focus()
        && craft::ui::runtime::overlay::top(&ctx) == Some(menu_id)
        && (crate::framework::escape_pressed(&ctx) || !craft::ui::runtime::keys::escape_places(&ctx).is_empty())
    {
        craft::ui::runtime::overlay::request_close(&ctx, menu_id, craft::ui::runtime::overlay::CloseReason::Escape);
    }
    let out = Menu::new(crate::tl!("Grip")).id(menu_id).opened_by(resp, Trigger::Manual).anchor(Anchor::Pointer).open(Bind::bound(&mut shown)).show(
        ui,
        |ui, _| {
            let vertex = options.contains(&cadcraft_engine::grips::GripAction::RemoveVertex);
            if MenuItem::new(crate::i18n::t(if vertex { "Stretch Vertex" } else { "Stretch" }).to_string()).show(ui).ran {
                chosen = Some(None);
            }
            for a in &options {
                if MenuItem::new(crate::i18n::t(a.label()).to_string()).show(ui).ran {
                    chosen = Some(Some(*a));
                }
            }
        },
    );
    let open = shown && out.output.closed.is_none() && chosen.is_none();
    // Opening by pointer leaves Enter, Space and typing with the command line, matching the
    // canvas shortcut menu (`context_menu::show`).
    if open && opened {
        crate::framework::return_focus_to_drawing(&ctx);
    }
    if !open {
        app.canvas.grip_menu = None;
    }
    let Some(choice) = chosen else { return };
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

/// The grip to show lengths for: the one shown under the cursor at `at` while no button is held,
/// no selection window, menu or popup is open and Layout Mode is off. None on one of several hot
/// grips: stretching them together shows no lengths either. None under a dynamic block grip,
/// which a click there drags instead.
pub(super) fn grip_to_measure(app: &mut CadApp, ui: &egui::Ui, xf: &Xf, at: Pos2) -> Option<(Handle, usize)> {
    if ui.input(|i| i.pointer.any_down())
        || app.session.pending_window.is_some()
        || app.canvas.layout.active(&app.session)
        || app.canvas.cycle.is_some()
        || app.canvas.dyn_menu.is_some()
        || app.canvas.vp_menu.is_some()
        || crate::framework::overlay_open(app, ui.ctx())
    {
        return None;
    }
    let st = app.session.state().ok()?;
    let selected = app.session.selection();
    // As `click_grip` prunes them: a hot grip left by an object no longer selected or shown
    // would not be stretched.
    let hot: Vec<_> = app.canvas.hot_grips.iter().filter(|(h, _)| selected.contains(h) && st.doc.entity(*h).is_some_and(|e| st.shows(e))).collect();
    let grip = visible_grip_at(app, xf, Some(at)).filter(|g| !(hot.len() > 1 && hot.contains(&g)))?;
    crate::dyngrips::at(app, xf, Some(at)).is_none().then_some(grip)
}

/// The grip a click at `hover` takes, if any: (object, grip index). A grip drawn there comes
/// first. Failing one, the group grip drawn at the centre of a boxed group (GROUPDISPLAYMODE 1)
/// takes the grip of a member at that point, which stretches with it, as a member's centre grip
/// lying there does.
pub(super) fn grip_at(app: &CadApp, xf: &Xf, hover: Option<Pos2>) -> Option<(Handle, usize)> {
    visible_grip_at(app, xf, hover).or_else(|| group_center_grip_at(app, xf, hover?))
}

/// The grip at a group's centre: a grip of one of its members, hidden by GROUPDISPLAYMODE 1,
/// lying at the group grip under `hp`.
fn group_center_grip_at(app: &CadApp, xf: &Xf, hp: Pos2) -> Option<(Handle, usize)> {
    let st = app.session.state().ok()?;
    let sel = app.session.selection();
    if app.session.settings.groupdisplaymode != 1 || !app.session.shows_grips(sel.len()) {
        return None;
    }
    let gs = app.session.settings.gripsize as f32;
    for g in boxed_groups(app, &st.doc, &sel) {
        let b = group_bounds(&st.doc, g);
        if b.is_empty() {
            continue;
        }
        let cr = Rect::from_center_size(xf.to_screen(b.center()), vec2(gs * 2.0, gs * 2.0));
        if !cr.expand(3.0).contains(hp) {
            continue;
        }
        for h in &g.members {
            let Some(e) = st.doc.entity(*h) else { continue };
            if !st.shows(e) || st.doc.layer(&e.common.layer).is_some_and(|l| l.locked) {
                continue;
            }
            if let Some(i) = cadcraft_engine::grips::shown_grips(&st.doc, e, st.anno_view()).into_iter().position(|p| cr.contains(xf.to_screen(p))) {
                return Some((*h, i));
            }
        }
    }
    None
}

/// The grip of a selected object under the cursor, if any: (object, grip index). Passes over
/// the members of a boxed group whose own grips are not shown (GROUPDISPLAYMODE 1), as the
/// drawing of the grips does, so a resting cursor finds only a grip that is drawn.
fn visible_grip_at(app: &CadApp, xf: &Xf, hover: Option<Pos2>) -> Option<(Handle, usize)> {
    let hp = hover?;
    let st = app.session.state().ok()?;
    let gs = app.session.settings.gripsize as f32;
    let sel = app.session.selection();
    if !app.session.shows_grips(sel.len()) {
        return None;
    }
    let hidden = hidden_members(app, &st.doc, &sel);
    for h in sel.iter().take(200) {
        let e = st.doc.entity(*h)?;
        if hidden.contains(h) || !st.shows(e) || st.doc.layer(&e.common.layer).is_some_and(|l| l.locked) {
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
