//! The scale grip of a selected layout viewport: a triangle pointing down at the viewport's
//! centre, as the list grip of a dynamic block. A click opens the status bar's scale list
//! ([`crate::vpscale`]) at the grip, and a choice sets that viewport's scale around the same view
//! centre (one undo step). A locked viewport says that it is locked instead.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, vec2};

use crate::CadApp;
use crate::canvas::Xf;
use crate::dyngrips::{list_closes, list_outline};
use crate::theme::Tokens;
use cadcraft_engine::doc::{EntityKind, Handle, Viewport};
use cadcraft_engine::geom::Vec2;

/// Most selected viewports whose grip is shown (as for the other grips).
const MAX_VIEWPORTS: usize = 200;

/// The selected layout viewports that are shown and not on a locked layer, each with its centre.
fn of_selection(app: &CadApp) -> Vec<(Handle, Vec2)> {
    let sel = app.session.selection();
    if !app.session.shows_grips(sel.len()) {
        return Vec::new();
    }
    // Inside a viewport (MSPACE) the canvas shows its model space, not the sheet.
    let Some(st) = app.session.state().ok().filter(|st| st.mspace.is_none()) else { return Vec::new() };
    sel.iter()
        .take(MAX_VIEWPORTS)
        .filter_map(|h| {
            let e = st.doc.entity(*h)?;
            let EntityKind::Viewport(v) = &e.kind else { return None };
            let locked_layer = st.doc.layer(&e.common.layer).is_some_and(|l| l.locked);
            (v.id != 1 && st.shows(e) && !locked_layer).then(|| (*h, v.center.xy()))
        })
        .collect()
}

fn viewport(app: &CadApp, h: Handle) -> Option<Viewport> {
    match &app.session.doc().ok()?.entity(h)?.kind {
        EntityKind::Viewport(v) => Some(v.clone()),
        _ => None,
    }
}

fn grip_size(app: &CadApp) -> f32 {
    app.session.settings.gripsize as f32
}

/// Whether `p` is on the grip at `c` (its box, a little larger, as for other grips).
fn hit(c: Pos2, gs: f32, p: Pos2) -> bool {
    Rect::from_points(&list_outline(c, gs)).expand(3.0).contains(p)
}

/// Draw the grips of the selected viewports; the one under the cursor warm, the one whose list is
/// open hot.
pub(crate) fn draw(app: &CadApp, painter: &Painter, xf: &Xf, rect: Rect, hover: Option<Pos2>) {
    let t = Tokens::get();
    let gs = grip_size(app);
    for (h, at) in of_selection(app) {
        let c = xf.to_screen(at);
        if !rect.contains(c) {
            continue;
        }
        let fill = if app.canvas.vp_menu.is_some_and(|(_, open, _)| open == h) {
            t.grip_hot
        } else if hover.is_some_and(|p| hit(c, gs, p)) {
            Color32::from_rgb(0xff, 0x7f, 0x9f)
        } else {
            t.grip
        };
        let stroke = Stroke::new(1.0, Color32::from_rgb(0x10, 0x30, 0x80));
        painter.add(Shape::convex_polygon(list_outline(c, gs).to_vec(), fill, stroke));
    }
}

/// The viewport whose scale grip is under `hover`, if any.
pub(crate) fn at(app: &CadApp, xf: &Xf, hover: Option<Pos2>) -> Option<Handle> {
    let p = hover?;
    let gs = grip_size(app);
    // A grip whose centre is off the canvas is not drawn, so it takes no click either.
    // Of grips on the same spot the last is drawn on top.
    of_selection(app).into_iter().rev().map(|(h, at)| (h, xf.to_screen(at))).find(|(_, c)| xf.rect.contains(*c) && hit(*c, gs, p)).map(|(h, _)| h)
}

/// A click on the scale grip of viewport `h`: open its list, or say that the viewport is locked.
pub(crate) fn click(app: &mut CadApp, h: Handle) {
    if viewport(app, h).is_some_and(|v| v.locked) {
        let locked = crate::tl!("Viewport is locked");
        app.session.echo(locked);
        app.set_status(locked);
        return;
    }
    let Ok(uid) = app.session.state().map(|st| st.uid) else { return };
    app.canvas.vp_menu = Some((uid, h, true));
}

/// The open scale list, under its grip. A choice sets the scale; a click elsewhere or Esc closes
/// it, and so does anything that takes the grip away.
pub(crate) fn menu(app: &mut CadApp, ctx: &egui::Context, xf: &Xf) {
    let Some((uid, h, fresh)) = app.canvas.vp_menu.take() else { return };
    // Another drawing can have a viewport with the same handle; a command or a dialog hides the grip.
    if app.session.state().ok().map(|st| st.uid) != Some(uid) || app.session.prompting() || app.shows_modal() {
        return;
    }
    let Some((_, at)) = of_selection(app).into_iter().find(|(x, at)| *x == h && xf.rect.contains(xf.to_screen(*at))) else { return };
    let Some(vp) = viewport(app, h).filter(|v| !v.locked) else { return };
    let gs = grip_size(app);
    let pos = xf.to_screen(at) + vec2(-gs, gs * 1.5);
    let mut chosen = None;
    let area = egui::Area::new(egui::Id::unique(("viewport-scale-list", h))).order(egui::Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_width(150.0);
            chosen = crate::vpscale::choices(app, ui, &vp);
        });
    });
    let closes = list_closes(app, ctx, &area.response, fresh);
    if let Some(scale) = chosen {
        crate::vpscale::set(app, h, scale);
    } else if !closes {
        app.canvas.vp_menu = Some((uid, h, false));
    }
}
