//! Named Viewports (View > Viewports > Named Viewports...): the drawing's saved model space
//! viewport configurations, with the selected one's tiles drawn as a preview. Restore runs
//! `vports.named` in the Model tab; in a layout it starts MVIEW Restore with the name, so the
//! viewports' corners are picked next. Delete runs `vports.named` with `delete`.

use cadcraft_doc::{Space, VportConfig, VportTile};
use cadcraft_engine::Input;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::layout_components::Row;
use egui::{Sense, Stroke, vec2};
use serde_json::{Value, json};

use super::{set_temp, temp};
use crate::CadApp;
use crate::theme::Tokens;

/// Draws the tiles of a configuration in a 180 x 120 box; tile coordinates (0, 0) are the bottom left.
fn preview(ui: &mut egui::Ui, tiles: &[VportTile], t: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(vec2(180.0, 120.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, t.panel);
    let at = |x: f64, y: f64| egui::pos2(rect.min.x + x.clamp(0.0, 1.0) as f32 * rect.width(), rect.max.y - y.clamp(0.0, 1.0) as f32 * rect.height());
    for tile in tiles.iter().filter(|t| t.min.is_finite() && t.max.is_finite()) {
        let r = egui::Rect::from_two_pos(at(tile.min.x, tile.min.y), at(tile.max.x, tile.max.y));
        p.rect_stroke(r, 0.0, Stroke::new(1.0, t.text_dim), egui::StrokeKind::Inside);
    }
    p.rect_stroke(rect, 0.0, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
}

/// Show the dialog; returns the command to run.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> Option<(&'static str, Value)> {
    let t = Tokens::get();
    let Ok(d) = app.session.doc() else {
        crate::dialogs::tool(
            ctx,
            egui::Id::unique("Named Viewports"),
            Dialog::new(crate::tl!("Named Viewports")).opened(Bind::bound(open)).resizable(true).overlay(|o| o.size(egui::vec2(420.0, 272.0))),
            |ui| {
                Text::new(crate::tl!("Open a drawing first.")).show(ui);
            },
        );
        return None;
    };
    let configs: Vec<(String, Vec<VportTile>)> = d.vports.iter().filter(|c| !c.is_active()).map(|c| (c.name.clone(), c.tiles.clone())).collect();
    let model = app.session.layout_space() == Space::Model;
    let current = if model { app.session.viewport_configuration() } else { None };
    let mut sel = temp::<String>(ctx, "namedvp_sel")
        .filter(|s| configs.iter().any(|c| c.0 == *s))
        .or_else(|| current.clone())
        .or_else(|| configs.first().map(|c| c.0.clone()));
    let mut action: Option<(&'static str, Value)> = None;
    let mut restore = false;
    let mut close = false;
    crate::dialogs::tool(
        ctx,
        egui::Id::unique("Named Viewports"),
        Dialog::new(crate::tl!("Named Viewports")).opened(Bind::bound(open)).resizable(true).overlay(|o| o.size(egui::vec2(420.0, 272.0))),
        |ui| {
            ui.set_min_width(400.0_f32.min(ui.available_width()));
            if model {
                Text::new(crate::tf!("Current name: {name}", name = current.as_deref().unwrap_or(VportConfig::ACTIVE))).show(ui);
            } else {
                Text::new(crate::tl!("Saved model space configurations to place in this layout")).shade(Shade::Muted).show(ui);
            }
            crate::dialogs::rule(ui);
            if configs.is_empty() {
                Text::new(crate::tl!("This drawing has no named viewport configurations.")).show(ui);
            }
            ui.horizontal_top(|ui| {
                egui::ScrollArea::vertical().id_salt("namedvp_list").max_height(120.0).min_scrolled_width(180.0).show(ui, |ui| {
                    ui.set_min_width(180.0);
                    for (name, _) in &configs {
                        let r = crate::dialogs::choice(ui, name, sel.as_deref() == Some(name.as_str()), false);
                        if r.clicks > 0 {
                            sel = Some(name.clone());
                        }
                        if r.clicks == 2 {
                            sel = Some(name.clone());
                            restore = true;
                        }
                    }
                });
                let tiles = sel.as_ref().and_then(|s| configs.iter().find(|c| c.0 == *s)).map(|c| c.1.as_slice()).unwrap_or_default();
                preview(ui, tiles, &t);
            });
            crate::dialogs::rule(ui);
            Row::new().show(ui, |ui, _| {
                let hint = if model {
                    crate::tl!("Show this configuration's viewports")
                } else {
                    crate::tl!("Place this configuration's viewports in the layout")
                };
                if Button::new(crate::tl!("Restore")).enabled(sel.is_some()).show(ui).response.on_hover_text(hint).clicked() {
                    restore = true;
                }
                if Button::new(crate::tl!("Delete"))
                    .enabled(sel.is_some())
                    .show(ui)
                    .response
                    .on_hover_text(crate::tl!("Delete the saved configuration"))
                    .clicked()
                    && let Some(n) = &sel
                {
                    action = Some(("vports.named", json!({ "name": n, "delete": true })));
                }
                if Button::new(crate::tl!("Close")).show(ui).clicked() {
                    close = true;
                }
            });
        },
    );
    if let Some(n) = sel.clone() {
        set_temp(ctx, "namedvp_sel", n);
    }
    if close {
        *open = false;
    }
    let Some(name) = sel.filter(|_| restore) else { return action };
    *open = false;
    if model {
        return Some(("vports.named", json!({ "name": name })));
    }
    // The viewports' corners are picked in the layout, as for MVIEW Restore.
    app.start("mview");
    if app.session.running.as_ref().is_some_and(|r| r.id == "mview") {
        for i in [Input::Keyword("Restore".into()), Input::Text(name)] {
            if let Err(e) = app.session.input(i) {
                app.session.echo(e.to_string());
                break;
            }
        }
    }
    None
}
