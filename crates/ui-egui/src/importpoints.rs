//! Import Points dialog window: file picker, format/delimiter selection, data preview table,
//! column mapping (X, Y, Z, Name, Code), and entity properties (layer, color, text height, offset, Z precision).

use cadcraft_engine::cmd::importpoints::{ColumnRole, is_sdr_file, parse_sdr_line, split_line};
use egui::{Ui, vec2};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::CadApp;
use crate::theme::Tokens;

const CONTENT_W: f32 = 524.0;
const ROW_H: f32 = 20.0;
const MATRIX_COL0_W: f32 = 156.0;
const MATRIX_COL1_W: f32 = 108.0;
const MATRIX_GAP: f32 = 12.0;
const MATRIX_COL2_W: f32 = CONTENT_W - MATRIX_COL0_W - MATRIX_COL1_W - 2.0 * MATRIX_GAP; // 236.0

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EntityStyleConfig {
    pub enabled: bool,
    pub layer: String,
    pub color: String,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImportPointsState {
    pub path: String,
    pub text: String,
    #[serde(default)]
    pub load_error: Option<String>,
    /// Path the currently loaded `text` belongs to (`None` if not loaded / invalidated).
    #[serde(default)]
    pub text_path: Option<String>,
    pub delimiter_idx: usize,
    pub custom_delimiter: String,
    pub coord_nez: bool,
    pub roles: Vec<ColumnRole>,
    #[serde(default = "default_true")]
    pub auto_roles: bool,
    pub point_entity_type: String,

    pub point_style: EntityStyleConfig,
    pub name_style: EntityStyleConfig,
    pub elev_style: EntityStyleConfig,
    pub code_style: EntityStyleConfig,

    pub text_height: f64,
    pub text_offset_enabled: bool,
    pub z_precision: u8,
}

impl Default for ImportPointsState {
    fn default() -> Self {
        Self {
            path: String::new(),
            text: String::new(),
            load_error: None,
            text_path: None,
            delimiter_idx: 0, // 0: Comma, 1: Tab, 2: Semicolon, 3: Space, 4: Dot, 5: Custom
            custom_delimiter: ":".to_string(),
            coord_nez: false,
            roles: Vec::new(),
            auto_roles: true,
            point_entity_type: "point".to_string(),
            point_style: EntityStyleConfig { enabled: true, layer: "Точки".into(), color: "ByLayer".into() },
            name_style: EntityStyleConfig { enabled: true, layer: "Имя".into(), color: "ByLayer".into() },
            elev_style: EntityStyleConfig { enabled: true, layer: "Отметка".into(), color: "blue".into() },
            code_style: EntityStyleConfig { enabled: true, layer: "Описание".into(), color: "red".into() },
            text_height: 0.25,
            text_offset_enabled: true,
            z_precision: 3,
        }
    }
}

fn section_frame(ui: &mut Ui, body: impl FnOnce(&mut Ui)) -> f32 {
    egui::Frame::group(ui.style())
        .show(ui, |ui| {
            ui.set_width(CONTENT_W);
            ui.set_max_width(CONTENT_W);
            body(ui);
        })
        .response
        .rect
        .width()
}

fn left_label(ui: &mut Ui, text: &str, width: f32) {
    ui.allocate_ui_with_layout(vec2(width, ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_width(width);
        ui.set_max_width(width);
        ui.add(egui::Label::new(text).truncate());
    });
}

fn fixed_combo(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, selected_text: &str, width: f32, add_contents: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(width, ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_width(width);
        ui.set_max_width(width);
        egui::ComboBox::from_id_salt(id).width(width).truncate().selected_text(selected_text).show_ui(ui, add_contents);
    });
}

fn color_combo(ui: &mut Ui, id: &str, cur_color: &mut String, width: f32) {
    let colors = [
        ("ByLayer", "ByLayer"),
        ("ByBlock", "ByBlock"),
        ("red", "Red"),
        ("yellow", "Yellow"),
        ("green", "Green"),
        ("cyan", "Cyan"),
        ("blue", "Blue"),
        ("magenta", "Magenta"),
        ("white", "White"),
    ];
    let cur_label = colors
        .iter()
        .find(|(c, _)| c.eq_ignore_ascii_case(cur_color))
        .map(|(_, l)| crate::i18n::t(l).to_string())
        .unwrap_or_else(|| cur_color.clone());

    fixed_combo(ui, id, &cur_label, width, |ui| {
        for (c, label) in colors {
            if ui.selectable_label(cur_color.eq_ignore_ascii_case(c), crate::i18n::t(label)).clicked() {
                *cur_color = c.to_string();
            }
        }
    });
}

fn layer_combo(ui: &mut Ui, app: &CadApp, id: &str, cur_layer: &mut String, total_w: f32) {
    let existing_layers: Vec<String> = app.session.doc().map(|d| d.layers.iter().map(|l| l.name.clone()).collect()).unwrap_or_default();

    ui.allocate_ui_with_layout(vec2(total_w, ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_width(total_w);
        ui.set_max_width(total_w);
        ui.spacing_mut().item_spacing.x = 2.0;

        if !existing_layers.is_empty() {
            let btn_w = 28.0;
            let text_w = (total_w - btn_w - 2.0).max(40.0);
            ui.add_sized([text_w, ROW_H], egui::TextEdit::singleline(cur_layer).desired_width(text_w));
            ui.allocate_ui_with_layout(vec2(btn_w, ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(btn_w);
                ui.set_max_width(btn_w);
                // Keep button_padding + icon_width strictly within btn_w so the dropdown arrow never expands Grid columns.
                ui.spacing_mut().button_padding.x = 3.0;
                ui.spacing_mut().icon_width = 12.0;
                egui::ComboBox::from_id_salt(id).width(btn_w).truncate().selected_text("").show_ui(ui, |ui| {
                    for l in &existing_layers {
                        if ui.selectable_label(cur_layer == l, l).clicked() {
                            *cur_layer = l.clone();
                        }
                    }
                });
            });
        } else {
            ui.add_sized([total_w, ROW_H], egui::TextEdit::singleline(cur_layer).desired_width(total_w));
        }
    });
}

fn no_picker_message() -> String {
    crate::tl!("Import Points: there is no file dialog here; run IMPORTPOINTS with the file's contents using its text parameter.").to_string()
}

fn no_file_system_message() -> String {
    crate::tl!("Import Points: there is no file system here; run IMPORTPOINTS with the file's contents using its text parameter.").to_string()
}

fn set_load_error(app: &mut CadApp, message: String) {
    if let Some(state) = &mut app.ui.import_points {
        state.load_error = Some(message);
    }
}

/// Browse...: pick a points file and load it. Where the host has no file dialog (the web), the
/// dialog says so instead of doing nothing.
pub fn pick_file(app: &mut CadApp) {
    let dir = app
        .ui
        .import_points
        .as_ref()
        .map(|s| {
            if s.path.is_empty() {
                String::new()
            } else {
                std::path::Path::new(&s.path).parent().unwrap_or(std::path::Path::new("")).to_string_lossy().to_string()
            }
        })
        .unwrap_or_default();
    let picked = app.pick_then(crate::Pick::Points(dir), |app, path| {
        load_file(app, &path);
        Ok(serde_json::Value::Null)
    });
    if picked.is_none() {
        set_load_error(app, no_picker_message());
    }
}

/// Update: load the typed path. The web has no file system to read a path from, so it points at
/// the `text` form instead.
pub fn load_file(app: &mut CadApp, path: &str) {
    let unreadable = app.services.no_file_system || cfg!(target_arch = "wasm32");
    let Some(state) = &mut app.ui.import_points else { return };
    state.path = path.to_string();
    state.load_error = None;
    state.text.clear();
    state.text_path = None;
    if unreadable {
        state.load_error = Some(no_file_system_message());
        return;
    }
    match cadcraft_engine::cmd::importpoints::read_file_text(path) {
        Some(text) => {
            state.text = text;
            state.text_path = Some(path.to_string());
        }
        None => {
            state.load_error = Some(crate::tf!("Cannot read file: {path}", path = path));
        }
    }
}

fn section_file(
    ui: &mut Ui,
    state: &mut ImportPointsState,
    action: &mut Option<(&'static str, serde_json::Value)>,
    pick_available: bool,
    paths_readable: bool,
) {
    section_frame(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;

            let label_w = 86.0;
            let btn_w = 88.0;
            let text_edit_w = CONTENT_W - label_w - btn_w * 2.0 - 3.0 * 6.0; // 244.0 px

            left_label(ui, crate::tl!("Path:"), label_w);
            let path_resp = ui.add_sized([text_edit_w, ROW_H], egui::TextEdit::singleline(&mut state.path).desired_width(text_edit_w));
            if path_resp.changed() {
                // Changing the source path invalidates text loaded for a previous file.
                state.text.clear();
                state.text_path = None;
                state.load_error = None;
            }

            let browse = ui.add_enabled_ui(pick_available, |ui| ui.add_sized([btn_w, ROW_H], egui::Button::new(crate::tl!("Browse...")))).inner;
            if browse.clicked() {
                *action = Some(("ui.pick_points_file", json!({})));
            }
            let update = ui
                .add_enabled_ui(paths_readable && !state.path.is_empty(), |ui| ui.add_sized([btn_w, ROW_H], egui::Button::new(crate::tl!("Update"))))
                .inner;
            if update.clicked() {
                state.load_error = None;
                state.text.clear();
                state.text_path = None;
                *action = Some(("ui.load_points_file", json!({ "path": state.path })));
            }
            if let Some(error) = &state.load_error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
        });
        if !paths_readable {
            ui.add(egui::Label::new(egui::RichText::new(no_file_system_message()).small()).wrap());
        } else if !pick_available {
            ui.add(egui::Label::new(egui::RichText::new(no_picker_message()).small()).wrap());
        }
    });
}

fn section_format(ui: &mut Ui, state: &mut ImportPointsState) {
    section_frame(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;

            // 88 + 4 = 92.0 px so delim_combo left edge aligns with path TextEdit above (86 + 6 = 92.0 px)
            let lbl_delim_w = 88.0;
            let delim_combo_w = 156.0;
            let lbl_sym_w = 48.0;
            let sym_edit_w = 26.0;
            let lbl_coord_w = 78.0;
            let radio_w = 52.0;

            left_label(ui, crate::tl!("Delimiter:"), lbl_delim_w);

            let delims = [
                crate::tl!("Comma ( , )"),
                crate::tl!("Tab ( \\t )"),
                crate::tl!("Semicolon ( ; )"),
                crate::tl!("Space ( )"),
                crate::tl!("Dot ( . )"),
                crate::tl!("Custom"),
            ];
            let cur_delim_text = delims.get(state.delimiter_idx).copied().unwrap_or(delims[0]);

            fixed_combo(ui, "delim_combo", cur_delim_text, delim_combo_w, |ui| {
                for (idx, name) in delims.iter().enumerate() {
                    ui.selectable_value(&mut state.delimiter_idx, idx, *name);
                }
            });

            left_label(ui, crate::tl!("Symbol:"), lbl_sym_w);

            ui.allocate_ui_with_layout(vec2(sym_edit_w, ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(sym_edit_w);
                ui.set_max_width(sym_edit_w);
                ui.add_enabled(
                    state.delimiter_idx == 5,
                    egui::TextEdit::singleline(&mut state.custom_delimiter).desired_width(sym_edit_w).align(egui::Align2::CENTER_CENTER),
                );
            });

            left_label(ui, crate::tl!("Coordinates:"), lbl_coord_w);

            ui.allocate_ui_with_layout(vec2(radio_w, ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(radio_w);
                ui.set_max_width(radio_w);
                ui.radio_value(&mut state.coord_nez, false, "X→Y↑");
            });
            ui.allocate_ui_with_layout(vec2(radio_w, ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(radio_w);
                ui.set_max_width(radio_w);
                ui.radio_value(&mut state.coord_nez, true, "X↑Y→");
            });
        });
    });
}

fn build_preview(state: &mut ImportPointsState) -> (Vec<Vec<String>>, usize, usize) {
    let delim_str = match state.delimiter_idx {
        1 => "\t",
        2 => ";",
        3 => " ",
        4 => ".",
        5 => {
            if state.custom_delimiter.is_empty() {
                ","
            } else {
                &state.custom_delimiter
            }
        }
        _ => ",",
    };

    let is_sdr = is_sdr_file(&state.text, &state.path);
    let lines: Vec<&str> = state.text.lines().collect();
    let mut preview_rows: Vec<Vec<String>> = Vec::new();
    let mut data_cols = 0usize;

    if is_sdr {
        for line in &lines {
            let l = line.trim();
            if l.is_empty() {
                continue;
            }
            if let Some((pt_id, n_sdr, e_sdr, z_sdr, code_sdr)) = parse_sdr_line(l) {
                let z_cell = z_sdr.map(|v| format!("{v:.3}")).unwrap_or_default();
                preview_rows.push(vec![pt_id, format!("{n_sdr:.3}"), format!("{e_sdr:.3}"), z_cell, code_sdr]);
                if preview_rows.len() >= 15 {
                    break;
                }
            }
        }
        if !preview_rows.is_empty() {
            data_cols = 5;
        }
    } else {
        for line in lines.iter() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') || l.starts_with("//") {
                continue;
            }
            let parts = split_line(l, delim_str);
            data_cols = data_cols.max(parts.len());
            if preview_rows.len() < 15 {
                preview_rows.push(parts.into_iter().map(String::from).collect());
            }
        }
    }

    // Keep minimum displayed column count separate from actual data columns.
    let display_cols = data_cols.max(5);

    while preview_rows.len() < 6 {
        preview_rows.push(vec!["—".to_string(); display_cols]);
    }

    // Infer roles from actual data columns before padding; defer until data is available.
    if data_cols > 0 {
        let can_infer = data_cols >= 2;
        if can_infer && (state.roles.is_empty() || state.auto_roles) {
            state.roles = vec![ColumnRole::Ignore; data_cols];
            if data_cols >= 5 {
                state.roles[0] = ColumnRole::Name;
                state.roles[1] = ColumnRole::X;
                state.roles[2] = ColumnRole::Y;
                state.roles[3] = ColumnRole::Z;
                state.roles[4] = ColumnRole::Code;
            } else if data_cols >= 4 {
                state.roles[0] = ColumnRole::Name;
                state.roles[1] = ColumnRole::X;
                state.roles[2] = ColumnRole::Y;
                state.roles[3] = ColumnRole::Z;
            } else if data_cols >= 3 {
                state.roles[0] = ColumnRole::X;
                state.roles[1] = ColumnRole::Y;
                state.roles[2] = ColumnRole::Z;
            } else if data_cols >= 2 {
                state.roles[0] = ColumnRole::X;
                state.roles[1] = ColumnRole::Y;
            }
            state.auto_roles = true;
        } else if state.roles.len() < data_cols {
            state.roles.resize(data_cols, ColumnRole::Ignore);
        }
    }

    (preview_rows, display_cols, data_cols)
}

fn role_options(coord_nez: bool) -> [(ColumnRole, &'static str); 6] {
    if coord_nez {
        [
            (ColumnRole::Ignore, crate::tl!("None")),
            (ColumnRole::X, "X↑"),
            (ColumnRole::Y, "Y→"),
            (ColumnRole::Z, "Z"),
            (ColumnRole::Name, crate::tl!("Name")),
            (ColumnRole::Code, crate::tl!("Description")),
        ]
    } else {
        [
            (ColumnRole::Ignore, crate::tl!("None")),
            (ColumnRole::X, "X→"),
            (ColumnRole::Y, "Y↑"),
            (ColumnRole::Z, "Z"),
            (ColumnRole::Name, crate::tl!("Name")),
            (ColumnRole::Code, crate::tl!("Description")),
        ]
    }
}

fn section_preview(ui: &mut Ui, state: &mut ImportPointsState, preview_rows: &[Vec<String>], max_cols: usize, data_cols: usize) {
    section_frame(ui, |ui| {
        // Use floating scrollbars so no dead 10-12px gutters are reserved on the right/bottom when scrolling isn't active.
        ui.style_mut().spacing.scroll = egui::style::ScrollStyle::floating();

        let scroll = if max_cols > 5 { egui::ScrollArea::both() } else { egui::ScrollArea::vertical() };

        scroll.auto_shrink([false, false]).min_scrolled_height(150.0).max_height(150.0).show(ui, |ui| {
            let spacing_x = 6.0;
            let total_spacing = (max_cols.saturating_sub(1)) as f32 * spacing_x;
            let col_w = ((CONTENT_W - total_spacing) / max_cols as f32).max(80.0);

            egui::Grid::new("points_preview_grid").striped(true).spacing(vec2(spacing_x, 4.0)).min_col_width(col_w).max_col_width(col_w).show(
                ui,
                |ui| {
                    let roles_list = role_options(state.coord_nez);
                    let original_roles = state.roles.clone();
                    let mut new_roles = original_roles.clone();

                    for col_idx in 0..max_cols {
                        let is_padding = col_idx >= data_cols;
                        let cur_role = if is_padding { ColumnRole::Ignore } else { new_roles.get(col_idx).copied().unwrap_or(ColumnRole::Ignore) };
                        let cur_text = roles_list.iter().find(|(r, _)| *r == cur_role).map(|(_, label)| *label).unwrap_or(crate::tl!("None"));

                        let mut selected_role = cur_role;
                        // Padding-only columns can't take a role; disable selectors for them.
                        ui.add_enabled_ui(!is_padding, |ui| {
                            fixed_combo(ui, ("col_role", col_idx), cur_text, col_w, |ui| {
                                for (r, label) in roles_list {
                                    ui.selectable_value(&mut selected_role, r, label);
                                }
                            });
                        });

                        if !is_padding && selected_role != cur_role {
                            if new_roles.len() < data_cols {
                                new_roles.resize(data_cols, ColumnRole::Ignore);
                            }
                            if selected_role != ColumnRole::Ignore
                                && let Some(other_idx) = new_roles.iter().position(|r| *r == selected_role)
                                && other_idx != col_idx
                            {
                                new_roles[other_idx] = cur_role;
                            }
                            if let Some(slot) = new_roles.get_mut(col_idx) {
                                *slot = selected_role;
                            }
                        }
                    }
                    if new_roles != original_roles {
                        state.auto_roles = false;
                    }
                    state.roles = new_roles;
                    ui.end_row();

                    for row in preview_rows {
                        for col_idx in 0..max_cols {
                            let val = row.get(col_idx).map(String::as_str).unwrap_or("—");
                            ui.allocate_ui_with_layout(vec2(col_w, 18.0), egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                                ui.set_width(col_w);
                                ui.set_max_width(col_w);
                                ui.add(egui::Label::new(val).truncate());
                            });
                        }
                        ui.end_row();
                    }
                },
            );
        });
    });
}

fn matrix_check_row(ui: &mut Ui, app: &CadApp, label: &str, id_prefix: &str, style: &mut EntityStyleConfig) {
    ui.allocate_ui_with_layout(vec2(MATRIX_COL0_W, ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_width(MATRIX_COL0_W);
        ui.set_max_width(MATRIX_COL0_W);
        ui.checkbox(&mut style.enabled, label);
    });
    color_combo(ui, &format!("{id_prefix}_color"), &mut style.color, MATRIX_COL1_W);
    layer_combo(ui, app, &format!("{id_prefix}_layer"), &mut style.layer, MATRIX_COL2_W);
    ui.end_row();
}

fn section_properties(ui: &mut Ui, app: &CadApp, state: &mut ImportPointsState, tokens: &Tokens) -> f32 {
    section_frame(ui, |ui| {
        egui::Grid::new("entity_matrix_grid").striped(false).spacing(vec2(MATRIX_GAP, 6.0)).min_col_width(0.0).show(ui, |ui| {
            // Header
            ui.allocate_ui_with_layout(vec2(MATRIX_COL0_W, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(MATRIX_COL0_W);
            });
            ui.allocate_ui_with_layout(vec2(MATRIX_COL1_W, 18.0), egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                ui.label(egui::RichText::new(crate::tl!("Color")).strong());
            });
            ui.allocate_ui_with_layout(vec2(MATRIX_COL2_W, 18.0), egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                ui.label(egui::RichText::new(crate::tl!("Layer")).strong());
            });
            ui.end_row();

            // Row 1: Point Entity Type
            ui.allocate_ui_with_layout(vec2(MATRIX_COL0_W, ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(MATRIX_COL0_W);
                ui.set_max_width(MATRIX_COL0_W);
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.checkbox(&mut state.point_style.enabled, "");

                let types = [
                    ("point", crate::tl!("Point")),
                    ("circle", crate::tl!("Circle")),
                    ("polyline", crate::tl!("Polyline")),
                    ("3dpolyline", crate::tl!("3D Polyline")),
                ];
                let cur_type_label = types.iter().find(|(t, _)| *t == state.point_entity_type).map(|(_, l)| *l).unwrap_or(crate::tl!("Point"));

                let combo_w = ui.available_width();
                fixed_combo(ui, "pt_type_combo", cur_type_label, combo_w, |ui| {
                    for (t, label) in types {
                        ui.selectable_value(&mut state.point_entity_type, t.to_string(), label);
                    }
                });
            });
            color_combo(ui, "pt_color", &mut state.point_style.color, MATRIX_COL1_W);
            layer_combo(ui, app, "pt_layer", &mut state.point_style.layer, MATRIX_COL2_W);
            ui.end_row();

            // Rows 2-4: Name, Elevation, Description
            matrix_check_row(ui, app, crate::tl!("Name"), "name", &mut state.name_style);
            matrix_check_row(ui, app, crate::tl!("Elevation"), "elev", &mut state.elev_style);
            matrix_check_row(ui, app, crate::tl!("Description"), "code", &mut state.code_style);
        });

        ui.add_space(4.0);
        ui.scope(|ui| {
            ui.visuals_mut().widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, tokens.control);
            ui.separator();
        });
        ui.add_space(4.0);

        // Common Text Settings aligned strictly to the 3 matrix columns above
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = MATRIX_GAP;

            ui.allocate_ui_with_layout(vec2(MATRIX_COL0_W, ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(MATRIX_COL0_W);
                ui.set_max_width(MATRIX_COL0_W);
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(crate::tl!("Text Height:"));
                let drag_w = ui.available_width();
                ui.add_sized([drag_w, ROW_H], egui::DragValue::new(&mut state.text_height).speed(0.01).range(0.01..=100.0));
            });

            ui.allocate_ui_with_layout(vec2(MATRIX_COL1_W, ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(MATRIX_COL1_W);
                ui.set_max_width(MATRIX_COL1_W);
                ui.checkbox(&mut state.text_offset_enabled, crate::tl!("Offset"));
            });

            ui.allocate_ui_with_layout(vec2(MATRIX_COL2_W, ROW_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(MATRIX_COL2_W);
                ui.set_max_width(MATRIX_COL2_W);
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(crate::tl!("Precision:"));

                let prec_labels = ["0", "0.0", "0.00", "0.000", "0.0000"];
                let cur_prec = prec_labels.get(state.z_precision as usize).copied().unwrap_or("0.000");
                let prec_w = ui.available_width();
                fixed_combo(ui, "precision_combo", cur_prec, prec_w, |ui| {
                    for (p, label) in prec_labels.iter().enumerate() {
                        ui.selectable_value(&mut state.z_precision, p as u8, *label);
                    }
                });
            });
        });
    })
}

fn build_import_params(state: &ImportPointsState) -> serde_json::Value {
    let delim_code = match state.delimiter_idx {
        1 => "tab",
        2 => "semicolon",
        3 => "space",
        4 => "dot",
        5 => "custom",
        _ => "comma",
    };
    let col_strings: Vec<String> = state
        .roles
        .iter()
        .map(|r| match r {
            ColumnRole::X => "x".to_string(),
            ColumnRole::Y => "y".to_string(),
            ColumnRole::Z => "z".to_string(),
            ColumnRole::Name => "name".to_string(),
            ColumnRole::Code => "code".to_string(),
            ColumnRole::Ignore => "ignore".to_string(),
        })
        .collect();

    json!({
        "path": if state.path.is_empty() { serde_json::Value::Null } else { json!(state.path) },
        "text": state.text,
        "delimiter": delim_code,
        "custom_delimiter": if state.custom_delimiter.is_empty() { "," } else { &state.custom_delimiter },
        "coord_nez": state.coord_nez,
        "columns": col_strings,
        "point_entity_type": state.point_entity_type,
        "point_style": state.point_style,
        "name_style": state.name_style,
        "elev_style": state.elev_style,
        "code_style": state.code_style,
        "text_height": state.text_height,
        "text_offset_enabled": state.text_offset_enabled,
        "z_precision": state.z_precision,
    })
}

fn section_buttons(
    ui: &mut Ui,
    outer_w: f32,
    state: &ImportPointsState,
    action: &mut Option<(&'static str, serde_json::Value)>,
    close_dialog: &mut bool,
) {
    let btn_w = 120.0;
    let btn_h = 26.0;
    let btn_gap = 16.0;
    let total_w = btn_w * 2.0 + btn_gap;
    let pad = ((outer_w - total_w) * 0.5).max(0.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(pad);

        let can_import = !state.path.is_empty() && state.text_path.as_deref() == Some(state.path.as_str());
        ui.add_enabled_ui(can_import, |ui| {
            if ui.add_sized([btn_w, btn_h], egui::Button::new(crate::tl!("Import"))).clicked() {
                *action = Some(("importpoints", build_import_params(state)));
                *close_dialog = true;
            }
        });

        ui.add_space(btn_gap);

        if ui.add_sized([btn_w, btn_h], egui::Button::new(crate::tl!("Cancel"))).clicked() {
            *close_dialog = true;
        }
    });
}

pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> Option<(&'static str, serde_json::Value)> {
    let t = Tokens::get();
    let pick_available = app.services.pick_points.is_some();
    let paths_readable = !app.services.no_file_system;
    let mut state = app.ui.import_points.clone().unwrap_or_default();
    let mut action = None;
    let mut close_dialog = false;

    egui::Window::new(crate::tl!("Import Points")).id(egui::Id::unique("Import Points Window")).open(open).collapsible(false).resizable(false).show(
        ctx,
        |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);

            section_file(ui, &mut state, &mut action, pick_available, paths_readable);
            section_format(ui, &mut state);

            let (preview_rows, max_cols, data_cols) = build_preview(&mut state);
            section_preview(ui, &mut state, &preview_rows, max_cols, data_cols);
            let outer_w = section_properties(ui, app, &mut state, &t);

            ui.add_space(4.0);
            section_buttons(ui, outer_w, &state, &mut action, &mut close_dialog);
        },
    );

    if close_dialog {
        *open = false;
    }
    app.ui.import_points = Some(state);
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_schema_uses_complete_input() {
        let mut state = ImportPointsState { text: "1,2\n".repeat(15) + "3,4,5\n6,7,8,9\n", ..ImportPointsState::default() };

        let (rows, display_cols, data_cols) = build_preview(&mut state);

        assert_eq!(rows.len(), 15);
        assert_eq!(data_cols, 4);
        assert!(display_cols >= data_cols);
        assert!(state.roles.len() >= data_cols);
    }

    #[test]
    fn reinfer_auto_roles_but_preserve_user_roles() {
        let mut state = ImportPointsState { text: "1\n2\n".to_string(), ..ImportPointsState::default() };
        build_preview(&mut state);
        assert!(state.auto_roles);

        state.text = "1,2,3,4,5\n".to_string();
        build_preview(&mut state);
        assert_eq!(state.roles.len(), 5);
        assert_eq!(state.roles[4], ColumnRole::Code);
        assert!(state.auto_roles);

        state.auto_roles = false;
        state.roles = vec![ColumnRole::X, ColumnRole::Y, ColumnRole::Ignore, ColumnRole::Ignore, ColumnRole::Ignore];
        state.text = "1,2,3,4,5,6\n".to_string();
        build_preview(&mut state);
        assert_eq!(state.roles[0], ColumnRole::X);
        assert_eq!(state.roles[1], ColumnRole::Y);
        assert_eq!(state.roles[4], ColumnRole::Ignore);
        assert!(!state.auto_roles);
    }
}
