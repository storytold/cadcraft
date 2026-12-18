//! Compact reference toolbar, file badges and placement of linked previews.
use super::{Act, Row, View};
use crate::{CadApp, theme::Tokens};
use egui::{Rect, Stroke, Ui, vec2};
use serde_json::json;

pub(super) fn file_icon(ui: &Ui, rect: Rect, row: &Row, changed: bool) {
    let t = Tokens::get();
    let p = ui.painter();
    let at = |x: f32, y: f32| rect.min + vec2(x, y) * (rect.width() / 24.);
    let color = match row.kind() {
        "PDF" => t.icon_point,
        "Image" => t.icon_accent,
        _ => t.icon,
    };
    let line = Stroke::new(1.35, color);
    p.add(egui::Shape::closed_line(vec![at(3., 2.), at(13., 2.), at(19., 8.), at(19., 21.), at(3., 21.)], line));
    p.add(egui::Shape::line(vec![at(13., 2.), at(13., 8.), at(19., 8.)], line));
    match row.kind() {
        "Image" => {
            p.circle_filled(at(7., 7.), 1.5, color);
            p.add(egui::Shape::line(vec![at(4., 16.), at(9., 10.), at(14., 15.)], line));
        }
        "PDF" => {
            p.text(at(9., 12.), egui::Align2::CENTER_CENTER, "P", egui::FontId::proportional(10.), color);
        }
        _ => {
            p.add(egui::Shape::closed_line(vec![at(6., 15.), at(9., 8.), at(13., 15.)], line));
        }
    }
    let status = if changed { "Changed" } else { &row.status };
    let ink = match status {
        "Loaded" => t.compare_this,
        "Not Found" | "Unresolved" => t.warn,
        "Changed" => t.icon_accent,
        _ => t.text_dim,
    };
    let center = at(18., 17.);
    let radius = rect.width() * 0.255;
    p.circle_filled(center, radius + 1., t.panel);
    p.circle_stroke(center, radius - 0.5, Stroke::new(1.35, ink));
    let mark = |x: f32, y: f32| center + vec2(x, y) * radius;
    let stroke = Stroke::new(1.6, ink);
    let segment = |a, b| {
        p.line_segment([a, b], stroke);
    };
    match status {
        "Loaded" => {
            p.add(egui::Shape::line(vec![mark(-0.53, 0.), mark(-0.15, 0.38), mark(0.54, -0.38)], stroke));
        }
        "Unloaded" => segment(mark(-0.54, 0.), mark(0.54, 0.)),
        "Not Found" => {
            segment(mark(-0.4, -0.4), mark(0.4, 0.4));
            segment(mark(0.4, -0.4), mark(-0.4, 0.4));
        }
        "Unresolved" => {
            segment(mark(0., -0.64), mark(0., 0.12));
            p.circle_filled(mark(0., 0.55), 0.85, ink);
        }
        "Changed" => {
            segment(mark(0., -0.6), center);
            segment(center, mark(0.48, 0.26));
        }
        "Unreferenced" => segment(mark(-0.5, 0.5), mark(0.5, -0.5)),
        _ => {
            p.circle_filled(center, radius * 0.28, ink);
        }
    }
}

fn view_switch(ui: &mut Ui, list: &mut bool) {
    let t = Tokens::get();
    let side = ui.spacing().interact_size.y + 3.;
    for (flat, title) in [(false, "Tree view"), (true, "List view")] {
        let selected = *list == flat;
        let (r, response) = ui.allocate_exact_size(vec2(side, side), egui::Sense::click());
        crate::icons::describe_control(ui, &response, title, Some(selected), false);
        let p = ui.painter();
        if !flat {
            p.rect_filled(Rect::from_min_size(r.min, vec2(side * 2., side)), 4., t.chrome_dark);
        }
        if selected || response.hovered() {
            p.rect_filled(r.shrink(1.), 3., if selected { t.selection_faded } else { t.control_hover });
        }
        if response.has_focus() {
            p.rect_stroke(r, 3., Stroke::new(1., t.accent), egui::StrokeKind::Inside);
        }
        let ink = if selected { t.icon_accent } else { t.text_dim };
        let stroke = Stroke::new(1.5, ink);
        let c = r.center();
        if !flat {
            p.line_segment([c + vec2(-6., -5.), c + vec2(-6., 5.)], stroke);
        }
        for y in [-5., 0., 5.] {
            let dx = if flat || y < 0. { -6. } else { -2. };
            if dx > -6. {
                p.line_segment([c + vec2(-6., y), c + vec2(dx, y)], stroke);
            }
            p.rect_filled(Rect::from_center_size(c + vec2(dx, y), vec2(3., 3.)), 0.5, ink);
            p.line_segment([c + vec2(dx + 3., y), c + vec2(7., y)], stroke);
        }
        if response.on_hover_text(crate::i18n::t(title)).clicked() {
            *list = flat;
        }
    }
}

fn dropdown(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui)) {
    let response = ui.menu_button(format!("{}    ", crate::i18n::t(title)), content).response;
    let p = response.rect.right_center() - vec2(9., 0.);
    ui.painter().add(egui::Shape::line(vec![p + vec2(-3., -1.5), p + vec2(0., 1.5), p + vec2(3., -1.5)], Stroke::new(1.5, Tokens::get().text_dim)));
}

pub(super) fn toolbar(ui: &mut Ui, view: &mut View, rows: &[Row], act: &mut Option<Act>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        dropdown(ui, "Attach", |ui| {
            if ui.button(crate::tl!("Drawing…")).clicked() {
                *act = Some(Act::Start("xattach"));
                ui.close();
            }
            if ui.button(crate::tl!("Image or PDF…")).clicked() {
                *act = Some(Act::PickMedia);
                ui.close();
            }
        });
        ui.add_enabled_ui(!rows.is_empty(), |ui| {
            dropdown(ui, "Reload", |ui| {
                if ui.button(crate::tl!("Reload All Changed")).clicked() {
                    *act = Some(Act::ReloadAll(true));
                    ui.close();
                }
                if ui.button(crate::tl!("Reload All")).clicked() {
                    *act = Some(Act::ReloadAll(false));
                    ui.close();
                }
            });
        });
        ui.add_space((ui.available_width() - 2. * (ui.spacing().interact_size.y + 3.) - 5.).max(0.));
        ui.spacing_mut().item_spacing.x = 0.;
        view_switch(ui, &mut view.list);
    });
    ui.horizontal(|ui| {
        let side = ui.spacing().interact_size.y;
        ui.add(
            egui::TextEdit::singleline(&mut view.search)
                .hint_text(crate::tl!("Search references"))
                .desired_width((ui.available_width() - side - 22.).max(55.)),
        );
        let (r, check) = ui.allocate_exact_size(vec2(side, side), egui::Sense::click());
        crate::icons::describe_control(ui, &check, "Check for Changes", None, false);
        let t = Tokens::get();
        if check.hovered() || check.has_focus() {
            ui.painter().rect_filled(r, 3., t.control_hover);
        }
        let center = r.center();
        let radius = side * 0.29;
        let stroke = Stroke::new(1.75, t.icon_accent);
        let arc = (0..=22).map(|i| center + egui::Vec2::angled(0.25 + i as f32 * 0.24) * radius).collect();
        ui.painter().add(egui::Shape::line(arc, stroke));
        let tip = center + egui::Vec2::angled(5.53) * radius;
        ui.painter().add(egui::Shape::line(vec![tip - vec2(4., 0.), tip, tip - vec2(0., 4.)], stroke));
        if check.on_hover_text(crate::tl!("Check for Changes")).clicked() {
            *act = Some(Act::Check);
        }
    });
}

#[derive(Clone)]
struct Placement {
    path: String,
    at: [f64; 2],
    width: f64,
}

pub(super) fn begin_placement(app: &CadApp, ctx: &egui::Context, path: String) -> Result<(), String> {
    let uid = app.session.state().map_err(|e| e.to_string())?.uid;
    let extension = path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    if !matches!(extension.as_str(), "pdf" | "png" | "jpeg" | "jpg" | "bmp" | "tif" | "tiff") {
        return Err(crate::tl!("Choose a PDF, PNG, JPEG, BMP or TIFF file").into());
    }
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("linked-placement").with(uid), Placement { path, at: [0., 0.], width: 100. }));
    Ok(())
}

pub(super) fn placement(app: &CadApp, ctx: &egui::Context, act: &mut Option<Act>) {
    let Ok(st) = app.session.state() else { return };
    let id = egui::Id::unique("linked-placement").with(st.uid);
    let Some(mut item) = ctx.data(|d| d.get_temp::<Placement>(id)) else { return };
    let mut open = true;
    let mut close = false;
    egui::Window::new(crate::tl!("Attach reference")).open(&mut open).resizable(false).collapsible(false).show(ctx, |ui| {
        ui.label(&item.path);
        if item.path.to_ascii_lowercase().ends_with(".pdf") {
            ui.label(crate::tl!("Page 1 will be linked as a raster preview."));
        }
        ui.horizontal(|ui| {
            ui.label(crate::tl!("Insertion point"));
            for (axis, n) in ["X ", "Y "].into_iter().zip(&mut item.at) {
                ui.add(egui::DragValue::new(n).prefix(axis));
            }
        });
        ui.horizontal(|ui| {
            ui.label(crate::tl!("Width in drawing units"));
            ui.add(egui::DragValue::new(&mut item.width));
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(item.width > 0., egui::Button::new(crate::tl!("Attach"))).clicked() {
                *act = Some(Act::Run("imageattach", json!({"path":item.path,"at":item.at,"width":item.width})));
                close = true;
            }
            if ui.button(crate::tl!("Cancel")).clicked() {
                close = true;
            }
        });
    });
    ctx.data_mut(|d| {
        if close || !open {
            d.remove::<Placement>(id)
        } else {
            d.insert_temp(id, item);
        }
    });
}
