//! Dockable raster image manager. Geometry changes go through engine commands; file probes run asynchronously.

use std::sync::Arc;

use cadcraft_engine::cmd::{ImageReference, image_references};
use cadcraft_engine::doc::{EntityKind, Handle};
use egui::RichText;
use serde_json::{Value, json};

use crate::docking::Panel;
use crate::{CadApp, Pick};

mod status;

/// IMAGE (without JSON parameters) opens the palette. The automation command still lists files.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if params.is_null() && cadcraft_engine::cmd::resolve_alias(id.trim_start_matches(['_', '.'])) == "image" {
        return Some(crate::docking::command(app, false, &json!({"operation": "open", "panel": Panel::Images.id()})));
    }
    None
}

type Rows = ((u64, u64), f64, Arc<Vec<ImageReference>>);

/// Count references from the in-memory drawing, as in the author's earlier CADCraft manager (Dievartis/cadcraft).
/// The independent file status probe never delays selection, editing or a repaint.
fn rows(app: &CadApp, ui: &egui::Ui) -> Arc<Vec<ImageReference>> {
    let Ok(st) = app.session.state() else { return Default::default() };
    let key = (st.uid, st.revision);
    let id = egui::Id::unique("raster-image-rows");
    let now = ui.input(|i| i.time);
    if let Some((cached, refreshed, rows)) = ui.data(|d| d.get_temp::<Rows>(id))
        && cached == key
        && now - refreshed < 1.0
    {
        return rows;
    }
    // Refresh loaded pixel dimensions too: the raster cache can change without an edit.
    let rows = Arc::new(image_references(&st.doc));
    ui.data_mut(|d| d.insert_temp(id, (key, now, rows.clone())));
    rows
}

fn status_label(status: &str) -> &str {
    match status {
        "Loaded" => crate::tl!("Loaded"),
        "Not Found" => crate::tl!("Not Found"),
        "Not loaded" => crate::tl!("Not loaded"),
        "Not checked" => crate::tl!("Not checked"),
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

/// Keep the host's asynchronous picker separate from the engine's IMAGEATTACH command.
/// pick_then binds the drawing. Also check the layout and viewport before using its answer.
fn pick_image(app: &mut CadApp, sizing: ImportSizing) -> Option<Result<Value, String>> {
    let state = app.session.try_state()?;
    let target = (state.uid, state.space.clone(), state.mspace);
    app.pick_then(Pick::Image, move |app, picked| {
        if !app.session.try_state().is_some_and(|s| (s.uid, &s.space, s.mspace) == (target.0, &target.1, target.2)) {
            return Err(crate::tl!("The drawing space changed. Choose the image again.").to_string());
        }
        let path = crate::xrefs::relative_to_host(app, &picked);
        crate::xrefs::kept_by_a_prompt(&path).map_err(|why| app.refuse_pick(why))?;
        app.run("imageattach", json!({"path": path, "dpi": sizing.dpi, "autoDpi": sizing.automatic, "unitMm": sizing.unit_mm}))
    })
}

#[derive(Clone, Copy, PartialEq)]
enum ImageSelection {
    None,
    One(Handle),
    Multiple,
}

// A file can have many independent placements. Follow the visible selection in the
// editing space, including inside a layout viewport, without changing the drawing.
fn image_selection(app: &CadApp) -> ImageSelection {
    let Some(store) = app.session.doc().ok().and_then(|d| d.space(&app.session.space())) else { return ImageSelection::None };
    let mut images = app.session.selection().into_iter().filter(|h| store.get(*h).is_some_and(|e| matches!(e.kind, EntityKind::Image(_))));
    match (images.next(), images.next()) {
        (Some(_), Some(_)) => ImageSelection::Multiple,
        (Some(h), None) => ImageSelection::One(h),
        _ => ImageSelection::None,
    }
}

fn placement_label(app: &CadApp, h: Handle) -> String {
    match app.session.doc().ok().and_then(|d| d.entity(h)).map(|e| &e.kind) {
        Some(EntityKind::Image(i)) => format!("{}  ({:.2}, {:.2})", h.hex(), i.insert.x, i.insert.y),
        _ => h.hex(),
    }
}

// A selection change invalidates drafts even when the drawing revision is unchanged.
fn editor_epoch(ui: &egui::Ui, target: Option<(u64, Handle)>) -> u64 {
    let id = egui::Id::unique("raster-image-editor-target");
    ui.data_mut(|d| {
        let (previous, mut epoch) = d.get_temp::<(Option<(u64, Handle)>, u64)>(id).unwrap_or_default();
        if previous != target {
            epoch = epoch.wrapping_add(1);
        }
        d.insert_temp(id, (target, epoch));
        epoch
    })
}

pub fn section(app: &mut CadApp, ui: &mut egui::Ui) {
    let Some(uid) = app.session.try_state().map(|st| st.uid) else {
        editor_epoch(ui, None);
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
    let host = app.session.try_state().and_then(|st| st.path.clone());
    let files = status::files(app, ui, uid, host, &rows);
    let row_status = |row: &ImageReference| status::row_status(row, files.as_deref());
    let search_id = egui::Id::unique("raster-image-search");
    let mut search = ui.data(|d| d.get_temp::<String>(search_id)).unwrap_or_default();
    let selected_id = egui::Id::unique("raster-image-selection");
    let mut selected: Option<(u64, String)> = ui.data(|d| d.get_temp(selected_id));
    let handle_id = egui::Id::unique("raster-image-placement");
    let pick_id = egui::Id::unique("raster-image-canvas-selection");
    let pick = image_selection(app);
    // Only a change on the canvas supersedes an explicit choice in the palette.
    let changed = ui.data_mut(|d| {
        let last = d.get_temp::<(u64, ImageSelection)>(pick_id);
        d.insert_temp(pick_id, (uid, pick));
        last != Some((uid, pick))
    });
    if changed {
        ui.data_mut(|d| d.remove::<(Handle, usize)>(handle_id));
        if let ImageSelection::One(h) = pick
            && let Some(e) = app.session.doc().ok().and_then(|d| d.entity(h))
            && let EntityKind::Image(i) = &e.kind
            && let Some(row) = rows.iter().find(|r| r.path == i.path)
        {
            let query = search.to_lowercase();
            if !row.name.to_lowercase().contains(&query) && !row.path.to_lowercase().contains(&query) {
                search.clear();
            }
            selected = Some((uid, row.path.clone()));
        }
    }
    let query = search.to_lowercase();
    let visible = |r: &ImageReference| query.is_empty() || r.name.to_lowercase().contains(&query) || r.path.to_lowercase().contains(&query);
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
    // COPY clears the drawing selection. Do not silently keep editing the
    // original when it is no longer the only placement of the file.
    let mut handle = match pick {
        ImageSelection::One(h) if changed && placements.contains(&h) => Some(h),
        ImageSelection::Multiple => None,
        _ if placements.len() == 1 => placements.first().copied(),
        _ => ui
            .data(|d| d.get_temp::<(Handle, usize)>(handle_id))
            .filter(|(h, count)| *count == placements.len() && placements.contains(h))
            .map(|(h, _)| h),
    };
    let can_attach = app.services.pick_image.is_some();
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(can_attach, egui::Button::new(crate::tl!("Attach..."))).clicked()
            && let Some(Err(e)) = pick_image(app, sizing)
        {
            app.set_status(e);
        }
        if ui.add_enabled(handle.is_some(), egui::Button::new(crate::tl!("Erase this placement"))).clicked()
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
    let visible = |r: &ImageReference| query.is_empty() || r.name.to_lowercase().contains(&query) || r.path.to_lowercase().contains(&query);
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
            let status = row_status(row);
            let color = if matches!(status, "Loaded" | "Not checked") { tokens.text } else { tokens.warn };
            ui.label(RichText::new(status_label(status)).color(color));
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
    // The handles above belong to the previous row. Do not edit or erase one on a row switch.
    if previous != selected {
        editor_epoch(ui, None);
        ui.data_mut(|d| d.remove::<(Handle, usize)>(handle_id));
        ui.ctx().request_repaint();
        return;
    }
    let Some(row) = selected.as_ref().and_then(|(_, path)| rows.iter().find(|r| &r.path == path)) else {
        editor_epoch(ui, None);
        ui.label(crate::tl!("No raster images match the search."));
        return;
    };
    ui.separator();
    ui.label(RichText::new(crate::tl!("File reference")).strong());
    ui.label(crate::tl!("Path:"));
    ui.label(&row.path);
    let status = ui.label(crate::tf!("Status: {status}", status = status_label(row_status(row))));
    ui.ctx().accesskit_node_builder(status.id, |node| node.set_live(egui::accesskit::Live::Polite));
    ui.label(crate::i18n::count(row.references as u64, "{n} reference", "{n} references"));
    if pick == ImageSelection::Multiple {
        editor_epoch(ui, None);
        ui.label(crate::tl!("Select one image in the drawing, or clear the selection to choose a placement here."));
        return;
    }
    if placements.len() > 1 {
        let label = ui.label(crate::tl!("Placement to edit"));
        egui::ComboBox::from_id_salt("image-reference-choice")
            .selected_text(handle.map_or_else(|| crate::tl!("Select a placement").to_string(), |h| placement_label(app, h)))
            .show_ui(ui, |ui| {
                for h in &placements {
                    ui.selectable_value(&mut handle, Some(*h), placement_label(app, *h));
                }
            })
            .response
            .labelled_by(label.id);
    }
    ui.data_mut(|d| match handle {
        Some(h) => {
            d.insert_temp(handle_id, (h, placements.len()));
        }
        None => d.remove::<(Handle, usize)>(handle_id),
    });
    if let Some(h) = handle {
        let image = app.session.doc().ok().and_then(|d| d.entity(h)).and_then(|e| match &e.kind {
            EntityKind::Image(i) => Some((i.clone(), e.common.image_position_locked())),
            _ => None,
        });
        if let Some((image, locked)) = image {
            let epoch = editor_epoch(ui, Some((uid, h)));
            ui.push_id((uid, h.hex()), |ui| edit_placement(app, ui, h, &image, locked, epoch));
        } else {
            editor_epoch(ui, None);
        }
    } else {
        editor_epoch(ui, None);
        ui.label(crate::tl!("Select a placement in the current space to edit or erase it."));
    }
    ui.separator();
    ui.label(RichText::new(crate::tl!("Plot / PDF")).strong());
    ui.label(crate::tl!("The loaded image is included in PDF output when its layer is plotted."));
}

/// A number belongs to the widget during a drag or text edit. Only the final change
/// reaches IMAGEEDIT. A different placement or a drawing revision invalidates the draft.
fn edit_number<T: Copy + PartialEq + Send + Sync + 'static>(
    ui: &mut egui::Ui,
    key: &str,
    revision: (u64, u64),
    initial: T,
    show: impl FnOnce(&mut egui::Ui, &mut T) -> egui::Response,
) -> Option<T> {
    let id = ui.make_persistent_id(("image-edit", key));
    let pending = ui.data(|d| d.get_temp::<((u64, u64), T)>(id)).filter(|(rev, _)| *rev == revision);
    let mut value = pending.map_or(initial, |(_, v)| v);
    let response = show(ui, &mut value);
    if !response.changed() && pending.is_none() {
        return None;
    }
    if !response.drag_stopped() && !response.lost_focus() && (response.dragged() || response.is_pointer_button_down_on() || response.has_focus()) {
        ui.data_mut(|d| d.insert_temp(id, (revision, value)));
        return None;
    }
    ui.data_mut(|d| d.remove::<((u64, u64), T)>(id));
    (value != initial).then_some(value)
}

/// Placement controls adapted from the author's earlier CADCraft work (Dievartis/cadcraft).
fn edit_placement(app: &mut CadApp, ui: &mut egui::Ui, handle: Handle, image: &cadcraft_engine::doc::Image, locked: bool, epoch: u64) {
    let Some(revision) = app.session.try_state().map(|st| (st.revision, epoch)) else { return };
    let mut params = json!({"handle": handle.hex()});
    egui::CollapsingHeader::new(crate::tl!("Placement")).default_open(true).show(ui, |ui| {
        if locked {
            ui.label(crate::tl!("Image position is locked."));
        }
        ui.add_enabled_ui(!locked, |ui| {
            let number = |ui: &mut egui::Ui, key: &str, label: &str, initial: f64| {
                let label = ui.label(label);
                edit_number(ui, key, revision, initial, |ui, value| {
                    let drag = egui::DragValue::new(value);
                    let drag = match key {
                        "width" | "height" => drag.range(0.000001..=1e12).clamp_existing_to_range(false),
                        "rotation" => drag.suffix("°"),
                        _ => drag,
                    };
                    ui.add(drag).labelled_by(label.id)
                })
            };
            ui.horizontal_wrapped(|ui| {
                let x = number(ui, "x", crate::tl!("X:"), image.insert.x);
                let y = number(ui, "y", crate::tl!("Y:"), image.insert.y);
                if x.is_some() || y.is_some() {
                    params["insert"] = json!([x.unwrap_or(image.insert.x), y.unwrap_or(image.insert.y), image.insert.z]);
                }
            });
            let old_width = image.size.x * image.u.xy().len();
            let old_height = image.size.y * image.v.xy().len();
            let lock_id = egui::Id::unique("image-aspect-lock");
            let mut lock: bool = ui.data(|d| d.get_temp(lock_id)).unwrap_or(true);
            ui.checkbox(&mut lock, crate::tl!("Lock aspect ratio"));
            ui.data_mut(|d| d.insert_temp(lock_id, lock));
            ui.horizontal_wrapped(|ui| {
                let width = number(ui, "width", crate::tl!("Width:"), old_width);
                let height = number(ui, "height", crate::tl!("Height:"), old_height);
                if width.is_some() || height.is_some() {
                    let (mut w, mut h) = (width.unwrap_or(old_width), height.unwrap_or(old_height));
                    if lock && old_width > 0.0 && old_height > 0.0 {
                        if width.is_some() {
                            h = old_height * w / old_width;
                        } else {
                            w = old_width * h / old_height;
                        }
                    }
                    params["width"] = json!(w);
                    params["height"] = json!(h);
                }
            });
            ui.horizontal_wrapped(|ui| {
                if let Some(angle) = number(ui, "rotation", crate::tl!("Rotation:"), image.u.y.atan2(image.u.x).to_degrees()) {
                    params["rotation"] = json!(angle);
                }
            });
        });
    });
    egui::CollapsingHeader::new(crate::tl!("Display")).default_open(true).show(ui, |ui| {
        for (key, label, initial) in [
            ("brightness", crate::tl!("Brightness"), image.brightness),
            ("contrast", crate::tl!("Contrast"), image.contrast),
            ("fade", crate::tl!("Fade"), image.fade),
        ] {
            if let Some(value) = edit_number(ui, key, revision, initial, |ui, v| ui.add(egui::Slider::new(v, 0..=100).text(label))) {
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
    use egui_kittest::kittest::{Queryable, by};

    #[test]
    fn image_manager_editor_epoch_invalidates_previous_placement() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let a = Some((1, Handle::parse_hex("10").unwrap()));
            let b = Some((1, Handle::parse_hex("11").unwrap()));
            let first = editor_epoch(ui, a);
            assert_eq!(editor_epoch(ui, a), first);
            assert_ne!(editor_epoch(ui, b), first);
            assert_ne!(editor_epoch(ui, a), first);
            let before_clear = editor_epoch(ui, a);
            editor_epoch(ui, None);
            assert_ne!(editor_epoch(ui, a), before_clear);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn image_manager_prefixes_open_the_panel_without_changing_json_listing() -> Result<(), String> {
        for name in ["_IMAGE", ".IMAGE", "_.IM"] {
            let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
            assert!(route(&mut app, name, &json!({})).is_none());
            route(&mut app, name, &Value::Null).ok_or("missing route")??;
            assert!(app.ui.docking.layout().contains(&Panel::Images));
        }
        Ok(())
    }

    #[test]
    fn image_manager_attach_uses_the_project_path_and_file_dpi() {
        let folder = std::env::temp_dir().join("cadcraft-image-project");
        let file = folder.join("plan.png");
        let services = crate::Services { pick_image: Some(Box::new(move || Some(file.to_string_lossy().into_owned()))), ..Default::default() };
        let mut app = CadApp::new(cadcraft_engine::Session::new(), services);
        app.session.state_mut().unwrap().path = Some(folder.join("drawing.dxf").to_string_lossy().into_owned());
        // An already loaded file is reused only if the relative reference matches.
        let raster = cadcraft_engine::doc::Raster::new(2, 1, vec![255; 8]).unwrap().with_dpi(Some([254.0, 254.0]));
        app.session.doc_mut().unwrap().rasters.insert("plan.png", std::sync::Arc::new(raster));
        let result = pick_image(&mut app, ImportSizing::default()).unwrap().unwrap();
        assert_eq!(result["path"], "plan.png");
        assert!((result["size"][0].as_f64().unwrap() - 0.2).abs() < 1e-9);
    }

    #[test]
    fn image_manager_rejects_a_picked_path_that_would_name_another_file() {
        let services = crate::Services { pick_image: Some(Box::new(|| Some("plan.png ".into()))), ..Default::default() };
        let mut app = CadApp::new(cadcraft_engine::Session::new(), services);
        let raster = cadcraft_engine::doc::Raster::new(2, 1, vec![255; 8]).unwrap();
        app.session.doc_mut().unwrap().rasters.insert("plan.png", std::sync::Arc::new(raster));
        assert!(pick_image(&mut app, ImportSizing::default()).unwrap().is_err());
    }

    #[test]
    fn image_manager_rejects_a_picker_answer_after_a_layout_change() {
        let services = crate::Services {
            pick_image: Some(Box::new(|| None)),
            start_pick: Some(Box::new(|_, answer| answer(Some("maps/plan.png".into())))),
            ..Default::default()
        };
        let mut app = CadApp::new(cadcraft_engine::Session::new(), services);
        pick_image(&mut app, ImportSizing::default()).unwrap().unwrap();
        app.session.state_mut().unwrap().space = cadcraft_engine::doc::Space::Paper("Layout1".into());
        app.finish_pick(&egui::Context::default());
        assert!(app.status.as_ref().is_some_and(|(msg, _)| msg.contains("drawing space changed")));
        assert_eq!(app.run("image", json!({})).unwrap()["images"], json!([]));
    }

    fn panel_harness(app: CadApp) -> egui_kittest::Harness<'static, CadApp> {
        egui_kittest::Harness::builder()
            .with_size(egui::vec2(650.0, 850.0))
            .with_context_setup(|ctx| {
                crate::framework::install_headless(ctx);
                crate::theme::install_fonts(ctx, "en");
            })
            .build_ui_state(|ui, app: &mut CadApp| section(app, ui), app)
    }

    #[test]
    fn image_manager_erases_only_the_chosen_placement() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let image = cadcraft_engine::doc::Image { name: "Map".into(), path: "map.png".into(), ..Default::default() };
        let first = app.session.add_entity(EntityKind::Image(image.clone())).unwrap();
        let second = app.session.add_entity(EntityKind::Image(image)).unwrap();
        let mut harness = panel_harness(app);
        harness.run();
        harness.get(by().role(egui::accesskit::Role::ComboBox).label("Placement to edit")).click();
        harness.run();
        harness.get_by_label(&placement_label(harness.state(), first)).click();
        harness.run();
        harness.get_by_label("Erase this placement").click();
        harness.run();
        let d = harness.state().session.doc().unwrap();
        assert!(d.entity(first).is_none() && d.entity(second).is_some());
        harness.state_mut().run("undo", json!({})).unwrap();
        assert!(harness.state().session.doc().unwrap().entity(first).is_some());
    }

    #[test]
    fn image_manager_copy_contrast_follows_the_selected_placement() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let image = cadcraft_engine::doc::Image { name: "Map".into(), path: "map.png".into(), ..Default::default() };
        let original = app.session.add_entity(EntityKind::Image(image)).unwrap();
        let mut harness = panel_harness(app);
        harness.run();
        let result = harness.state_mut().run("copy", json!({"handles": [original.hex()], "delta": [20, 0], "count": 2})).unwrap();
        let copy = |i: usize| Handle::parse_hex(result["handles"][i].as_str().unwrap()).unwrap();
        let (middle, last) = (copy(0), copy(1));
        harness.state_mut().session.set_selection(vec![last]);
        harness.run();
        let rect = harness.get(by().role(egui::accesskit::Role::Slider).label("Contrast")).rect();
        harness.hover_at(rect.center());
        harness.run();
        harness.drag_at(rect.center());
        harness.step();
        harness.hover_at(rect.center() + egui::vec2(rect.width() * 0.3, 0.0));
        harness.step();
        harness.drop_at(rect.center() + egui::vec2(rect.width() * 0.3, 0.0));
        harness.run();
        let contrasts = |app: &CadApp| {
            [original, middle, last].map(|h| match &app.session.doc().unwrap().entity(h).unwrap().kind {
                EntityKind::Image(i) => i.contrast,
                _ => panic!("expected an image"),
            })
        };
        let values = contrasts(harness.state());
        assert!(matches!(values, [50, 50, 51..=100]), "contrasts: {values:?}");
        harness.state_mut().run("undo", json!({})).unwrap();
        assert_eq!(contrasts(harness.state()), [50; 3]);
    }

    #[test]
    fn image_manager_copy_requires_an_unambiguous_target() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let image = cadcraft_engine::doc::Image { name: "Map".into(), path: "map.png".into(), ..Default::default() };
        let original = app.session.add_entity(EntityKind::Image(image)).unwrap();
        let mut harness = panel_harness(app);
        harness.run();
        let result = harness.state_mut().run("copy", json!({"handles": [original.hex()], "delta": [20, 0]})).unwrap();
        let copy = Handle::parse_hex(result["handles"][0].as_str().unwrap()).unwrap();
        harness.run();
        assert!(harness.query(by().role(egui::accesskit::Role::Slider).label("Contrast")).is_none());
        harness.state_mut().session.set_selection(vec![copy]);
        harness.run();
        assert!(harness.query(by().role(egui::accesskit::Role::Slider).label("Contrast")).is_some());
        harness.state_mut().session.set_selection(vec![original, copy]);
        harness.run();
        assert!(harness.query(by().role(egui::accesskit::Role::Slider).label("Contrast")).is_none());
        harness.state_mut().session.set_selection(vec![]);
        harness.run();
        assert!(harness.query(by().role(egui::accesskit::Role::Slider).label("Contrast")).is_none());
        harness.get(by().role(egui::accesskit::Role::ComboBox).label("Placement to edit")).click();
        harness.run();
        harness.get_by_label(&placement_label(harness.state(), copy)).click();
        harness.run();
        harness.get_by_label("Erase this placement").click();
        harness.run();
        let d = harness.state().session.doc().unwrap();
        assert!(d.entity(original).is_some() && d.entity(copy).is_none());
    }

    #[test]
    fn image_manager_one_drag_is_one_undo_step() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let image = cadcraft_engine::doc::Image { name: "Map".into(), path: "map.png".into(), ..Default::default() };
        let h = app.session.add_entity(EntityKind::Image(image)).unwrap();
        let brightness = |app: &CadApp| match &app.session.doc().unwrap().entity(h).unwrap().kind {
            EntityKind::Image(i) => i.brightness,
            _ => panic!("expected an image"),
        };
        let initial = brightness(&app);
        let mut harness = panel_harness(app);
        harness.run();
        let rect = harness.get(by().role(egui::accesskit::Role::Slider).label("Brightness")).rect();
        harness.hover_at(rect.center());
        harness.run();
        harness.drag_at(rect.center());
        harness.step();
        let mut at = rect.center();
        for i in 1..=3 {
            at.x = rect.center().x + rect.width() * (i as f32 * 0.1);
            harness.hover_at(at);
            harness.step();
            assert_eq!(brightness(harness.state()), initial);
        }
        harness.drop_at(at);
        harness.run();
        assert!(brightness(harness.state()) > initial);
        harness.state_mut().run("undo", json!({})).unwrap();
        assert_eq!(brightness(harness.state()), initial);
    }

    #[test]
    fn image_manager_lists_loaded_placements_before_any_file_probe() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let image = cadcraft_engine::doc::Image { name: "Map".into(), path: "map.png".into(), ..Default::default() };
        app.session.add_entity(EntityKind::Image(image.clone())).unwrap();
        app.session.add_entity(EntityKind::Image(image)).unwrap();
        let raster = cadcraft_engine::doc::Raster::new(2, 1, vec![255; 8]).unwrap();
        app.session.doc_mut().unwrap().rasters.insert("map.png", Arc::new(raster));

        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let refs = rows(&app, ui);
            assert_eq!(refs.len(), 1);
            assert_eq!(refs[0].references, 2);
            assert_eq!(refs[0].pixels, Some([2, 1]));
            assert_eq!(status::row_status(&refs[0], None), "Loaded");
        });
        output.textures_delta.clear();

        let report = app.run("image", json!({})).unwrap();
        assert_eq!(report["images"][0]["references"], json!(2));
        assert_eq!(report["images"][0]["status"], json!("Loaded"));
        assert_eq!(report["images"][0]["pixels"], json!([2, 1]));
    }

    #[test]
    fn image_palette_keeps_the_headless_listing_available() -> Result<(), String> {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.run("image", Value::Null)?;
        assert!(app.ui.docking.layout().contains(&Panel::Images));
        assert_eq!(app.run("image", json!({}))?["images"], json!([]));
        Ok(())
    }
}
