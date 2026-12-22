//! Dockable raster image manager. Geometry changes and file reads go through engine commands.

use cadcraft_engine::doc::{EntityKind, Handle};
use egui::RichText;
use serde_json::{Value, json};

use crate::docking::Panel;
use crate::{CadApp, Pick};

/// IMAGE (without JSON parameters) opens the palette. The automation command still lists files.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if params.is_null() && cadcraft_engine::cmd::resolve_alias(id) == "image" {
        return Some(crate::docking::command(app, false, &json!({"operation": "open", "panel": Panel::Images.id()})));
    }
    None
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    name: String,
    path: String,
    status: String,
    references: usize,
    pixels: Option<[u32; 2]>,
}

type Rows = ((u64, u64), std::sync::Arc<Vec<Row>>);

/// List the file references of the whole drawing, as the original manager did.
fn rows(app: &mut CadApp, ui: &egui::Ui) -> std::sync::Arc<Vec<Row>> {
    let Ok(st) = app.session.state() else { return Default::default() };
    let key = (st.uid, st.revision);
    let id = egui::Id::unique("raster-image-rows");
    if let Some((cached, rows)) = ui.data(|d| d.get_temp::<Rows>(id))
        && cached == key
    {
        return rows;
    }
    let Ok(result) = app.session.execute("image", &json!({})) else { return Default::default() };
    let Some(items) = result.get("images").and_then(Value::as_array) else { return Default::default() };
    let rows = std::sync::Arc::new(
        items
            .iter()
            .filter_map(|item| {
                Some(Row {
                    name: item.get("name")?.as_str()?.to_string(),
                    path: item.get("path")?.as_str()?.to_string(),
                    status: item.get("status")?.as_str()?.to_string(),
                    references: item.get("references").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(0),
                    pixels: item
                        .get("pixels")
                        .and_then(Value::as_array)
                        .and_then(|p| Some([u32::try_from(p.first()?.as_u64()?).ok()?, u32::try_from(p.get(1)?.as_u64()?).ok()?])),
                })
            })
            .collect::<Vec<_>>(),
    );
    ui.data_mut(|d| d.insert_temp(id, (key, rows.clone())));
    rows
}

fn status_label(status: &str) -> &str {
    match status {
        "Loaded" => crate::tl!("Loaded"),
        "Not Found" => crate::tl!("Not Found"),
        "Not loaded" => crate::tl!("Not loaded"),
        _ => status,
    }
}

#[derive(Clone)]
struct ImportSizing {
    automatic: bool,
    dpi: f64,
    unit_mm: f64,
}
impl Default for ImportSizing {
    fn default() -> Self {
        Self { automatic: true, dpi: 96.0, unit_mm: 1.0 }
    }
}

pub fn section(app: &mut CadApp, ui: &mut egui::Ui) {
    let Some(uid) = app.session.try_state().map(|st| st.uid) else {
        ui.label(crate::tl!("No drawing is open."));
        return;
    };
    let sizing_id = egui::Id::unique("raster-image-import");
    let mut sizing = ui.data(|d| d.get_temp::<ImportSizing>(sizing_id)).unwrap_or_default();
    ui.collapsing(crate::tl!("Import sizing"), |ui| {
        ui.checkbox(&mut sizing.automatic, crate::tl!("Read resolution from file"));
        ui.horizontal_wrapped(|ui| {
            let label = ui.label(if sizing.automatic { crate::tl!("Fallback resolution (DPI)") } else { crate::tl!("Resolution (DPI)") });
            ui.add(egui::DragValue::new(&mut sizing.dpi).range(1.0..=1e6)).labelled_by(label.id);
        });
        ui.horizontal_wrapped(|ui| {
            let label = ui.label(crate::tl!("Millimetres per drawing unit"));
            ui.add(egui::DragValue::new(&mut sizing.unit_mm).range(0.000001..=1e12)).labelled_by(label.id);
        });
        ui.label(crate::tl!("1 for millimetres, 25.4 for inches, 1000 for metres."));
    });
    ui.data_mut(|d| d.insert_temp(sizing_id, sizing.clone()));
    let rows = rows(app, ui);
    let search_id = egui::Id::unique("raster-image-search");
    let mut search = ui.data(|d| d.get_temp::<String>(search_id)).unwrap_or_default();
    let query = search.to_lowercase();
    let visible = |r: &Row| query.is_empty() || r.name.to_lowercase().contains(&query) || r.path.to_lowercase().contains(&query);
    let selected_id = egui::Id::unique("raster-image-selection");
    let mut selected: Option<(u64, String)> = ui.data(|d| d.get_temp(selected_id));
    if !selected.as_ref().is_some_and(|(id, path)| *id == uid && rows.iter().any(|r| &r.path == path && visible(r))) {
        selected = rows.iter().find(|r| visible(r)).map(|r| (uid, r.path.clone()));
    }
    let selected_path = selected.as_ref().map(|(_, path)| path.as_str());
    let placements: Vec<Handle> = app
        .session
        .doc()
        .ok()
        .and_then(|d| d.space(&app.session.space()))
        .map(|store| {
            store
                .iter()
                .filter_map(|e| match &e.kind {
                    EntityKind::Image(i) if Some(i.path.as_str()) == selected_path => Some(e.handle),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let handle_id = egui::Id::unique("raster-image-placement");
    let mut handle = ui.data(|d| d.get_temp::<(u64, Handle)>(handle_id)).filter(|(id, h)| *id == uid && placements.contains(h)).map(|(_, h)| h);
    if handle.is_none() && placements.len() == 1 {
        handle = placements.first().copied();
    }
    let can_attach = app.services.pick_image.is_some();
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(can_attach, egui::Button::new(crate::tl!("Attach..."))).clicked()
            && let Some(Err(e)) = app.pick_then(Pick::Image, move |app, path| {
                app.run("imageattach", json!({"path": path, "dpi": sizing.dpi, "autoDpi": sizing.automatic, "unitMm": sizing.unit_mm}))
            })
        {
            app.set_status(e);
        }
        if ui.add_enabled(selected_path.is_some() && !app.services.no_file_system, egui::Button::new(crate::tl!("Reload"))).clicked()
            && let Some(path) = selected_path
            && let Err(e) = app.run("imagereload", json!({"path": path}))
        {
            app.set_status(e);
        }
        if ui.add_enabled(handle.is_some(), egui::Button::new(crate::tl!("Detach"))).clicked()
            && let Some(h) = handle
            && let Err(e) = app.run("erase", json!({"handles": [h.hex()]}))
        {
            app.set_status(e);
        }
    });
    if !can_attach {
        ui.label(crate::tl!("Attaching a file from this palette requires a file picker."));
    }
    let label = ui.label(crate::tl!("Search images"));
    ui.add(egui::TextEdit::singleline(&mut search).hint_text(crate::tl!("Search images..."))).labelled_by(label.id);
    ui.data_mut(|d| d.insert_temp(search_id, search.clone()));
    let query = search.to_lowercase();
    let visible = |r: &Row| query.is_empty() || r.name.to_lowercase().contains(&query) || r.path.to_lowercase().contains(&query);
    let previous = selected.clone();
    ui.separator();
    let tokens = crate::theme::Tokens::get();
    egui::Grid::new("image-manager-list").striped(true).num_columns(4).show(ui, |ui| {
        for heading in [crate::tl!("Name"), crate::tl!("Status"), crate::tl!("References"), crate::tl!("Pixels")] {
            ui.label(RichText::new(heading).strong());
        }
        ui.end_row();
        for row in rows.iter().filter(|r| visible(r)) {
            let name = if row.name.is_empty() { &row.path } else { &row.name };
            if ui.selectable_label(selected.as_ref().is_some_and(|(_, path)| path == &row.path), name).clicked() {
                selected = Some((uid, row.path.clone()));
            }
            let color = if row.status == "Loaded" { tokens.text } else { tokens.warn };
            ui.label(RichText::new(status_label(&row.status)).color(color));
            ui.label(row.references.to_string());
            ui.label(row.pixels.map_or("—".to_string(), |p| format!("{} × {}", p[0], p[1])));
            ui.end_row();
        }
    });
    if selected.as_ref().is_some_and(|(_, path)| !rows.iter().any(|r| &r.path == path && visible(r))) {
        selected = None;
    }
    ui.data_mut(|d| {
        if let Some(sel) = &selected {
            d.insert_temp(selected_id, sel.clone());
        } else {
            d.remove::<(u64, String)>(selected_id);
        }
    });
    // The handles above belong to the previous row. Do not edit or detach one on a row switch.
    if previous != selected {
        ui.data_mut(|d| d.remove::<(u64, Handle)>(handle_id));
        ui.ctx().request_repaint();
        return;
    }
    let Some(row) = selected.as_ref().and_then(|(_, path)| rows.iter().find(|r| &r.path == path)) else {
        ui.label(crate::tl!("No raster images match the search."));
        return;
    };
    ui.separator();
    ui.label(RichText::new(crate::tl!("File reference")).strong());
    ui.label(crate::tl!("Path:"));
    ui.label(&row.path);
    ui.label(crate::tf!("Status: {status}", status = status_label(&row.status)));
    ui.label(crate::tf!("{count} reference(s)", count = row.references));
    if placements.len() > 1 {
        let label = ui.label(crate::tl!("Placement to edit"));
        egui::ComboBox::from_id_salt("image-reference-choice")
            .selected_text(handle.map_or_else(|| crate::tl!("Select a placement").to_string(), |h| h.hex()))
            .show_ui(ui, |ui| {
                for h in &placements {
                    ui.selectable_value(&mut handle, Some(*h), h.hex());
                }
            })
            .response
            .labelled_by(label.id);
    }
    if let Some(h) = handle {
        ui.data_mut(|d| d.insert_temp(handle_id, (uid, h)));
        let image = app.session.doc().ok().and_then(|d| d.entity(h)).and_then(|e| match &e.kind {
            EntityKind::Image(i) => Some(i.clone()),
            _ => None,
        });
        if let Some(image) = image {
            ui.push_id((uid, h.hex()), |ui| edit_placement(app, ui, h, &image));
        }
    } else {
        ui.label(crate::tl!("Select a placement in the current space to edit or detach it."));
    }
    ui.separator();
    ui.label(RichText::new(crate::tl!("Plot / PDF")).strong());
    ui.label(crate::tl!("The loaded image is included in PDF output when its layer is plotted."));
}

/// The placement and display controls from the fork; each change goes through IMAGEEDIT.
fn edit_placement(app: &mut CadApp, ui: &mut egui::Ui, handle: Handle, image: &cadcraft_engine::doc::Image) {
    let mut params = json!({"handle": handle.hex()});
    egui::CollapsingHeader::new(crate::tl!("Placement")).default_open(true).show(ui, |ui| {
        let mut x = image.insert.x;
        let mut y = image.insert.y;
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("X:");
            changed |= ui.add(egui::DragValue::new(&mut x)).labelled_by(label.id).changed();
            let label = ui.label("Y:");
            changed |= ui.add(egui::DragValue::new(&mut y)).labelled_by(label.id).changed();
        });
        if changed {
            params["insert"] = json!([x, y, image.insert.z]);
        }
        let old_width = image.size.x * image.u.xy().len();
        let old_height = image.size.y * image.v.xy().len();
        let (mut width, mut height) = (old_width, old_height);
        let lock_id = egui::Id::unique("image-aspect-lock");
        let mut lock: bool = ui.data(|d| d.get_temp(lock_id)).unwrap_or(true);
        ui.checkbox(&mut lock, crate::tl!("Lock aspect ratio"));
        ui.data_mut(|d| d.insert_temp(lock_id, lock));
        let mut width_changed = false;
        let mut height_changed = false;
        ui.horizontal_wrapped(|ui| {
            let label = ui.label(crate::tl!("Width:"));
            width_changed = ui.add(egui::DragValue::new(&mut width).range(0.000001..=1e12)).labelled_by(label.id).changed();
            let label = ui.label(crate::tl!("Height:"));
            height_changed = ui.add(egui::DragValue::new(&mut height).range(0.000001..=1e12)).labelled_by(label.id).changed();
        });
        if width_changed || height_changed {
            if lock && old_width > 0.0 && old_height > 0.0 {
                if width_changed {
                    height = old_height * width / old_width;
                } else {
                    width = old_width * height / old_height;
                }
            }
            params["width"] = json!(width);
            params["height"] = json!(height);
        }
        let mut angle = image.u.y.atan2(image.u.x).to_degrees();
        ui.horizontal_wrapped(|ui| {
            let label = ui.label(crate::tl!("Rotation:"));
            if ui.add(egui::DragValue::new(&mut angle).suffix("°")).labelled_by(label.id).changed() {
                params["rotation"] = json!(angle);
            }
        });
    });
    egui::CollapsingHeader::new(crate::tl!("Display")).default_open(true).show(ui, |ui| {
        for (key, label, initial) in [
            ("brightness", crate::tl!("Brightness"), image.brightness),
            ("contrast", crate::tl!("Contrast"), image.contrast),
            ("fade", crate::tl!("Fade"), image.fade),
        ] {
            let mut value = initial;
            if ui.add(egui::Slider::new(&mut value, 0..=100).text(label)).changed() {
                params[key] = json!(value);
            }
        }
        let mut transparency = image.display & 8 != 0;
        if ui
            .checkbox(&mut transparency, crate::tl!("Transparency"))
            .on_hover_text(crate::tl!("Stores the DXF image transparency flag. Source pixel alpha is already drawn by CADCraft."))
            .changed()
        {
            params["transparency"] = json!(transparency);
        }
        let mut clipping = image.clipping;
        if ui.add_enabled(image.clip.len() >= 2, egui::Checkbox::new(&mut clipping, crate::tl!("Apply clip boundary"))).changed() {
            params["clipping"] = json!(clipping);
        }
    });
    if params.as_object().is_some_and(|p| p.len() > 1)
        && let Err(error) = app.run("imageedit", params)
    {
        app.set_status(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_palette_keeps_the_headless_listing_available() -> Result<(), String> {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.run("image", Value::Null)?;
        assert!(app.ui.docking.layout().contains(&Panel::Images));
        assert_eq!(app.run("image", json!({}))?["images"], json!([]));
        Ok(())
    }
}
