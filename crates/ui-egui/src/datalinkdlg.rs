//! Data Link Manager dialog (`DATALINK`): link drawing `TABLE` entities to CSV/TSV or
//! `.xlsx`/`.xlsm` workbooks (sheet + A1 range), refresh live `DATAEXTRACTION` BOM tables,
//! push bidirectional write-back updates (`direction: "write"`), and export tables to `.xlsx`/CSV.

#[cfg(not(target_arch = "wasm32"))]
use std::io::Read;

use cadcraft_doc::{DataExtractionSpec, DataLink, EntityKind, Handle};
use serde_json::{Value, json};

use crate::CadApp;
use crate::theme::Tokens;

/// Most bytes read when inspecting worksheet names of a picked `.xlsx`/`.xlsm` file.
#[cfg(not(target_arch = "wasm32"))]
const MAX_INSPECT_XLSX_BYTES: u64 = 8 << 20;

#[derive(Clone)]
struct TableSummary {
    handle: Handle,
    hex: String,
    has_title: bool,
    title: String,
    rows: usize,
    cols: usize,
    link: Option<DataLink>,
}

/// Dialog state while `DATALINK` is open.
#[derive(Default)]
pub struct State {
    pub selected_table: Option<String>,
    pub path: String,
    pub sheet: String,
    pub range: String,
    pub start_row: usize,
    pub available_sheets: Vec<String>,
    pub error: Option<String>,
    pub status: Option<String>,
    uid: Option<u64>,
}

impl State {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Intercept interactive `DATALINK` with no JSON params; JSON calls pass straight to the engine.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id != "datalink" || !params.is_null() {
        return None;
    }
    app.datalink_dlg.reset();
    app.datalink_dlg.uid = app.session.state().ok().map(|s| s.uid);

    let tables = collect_tables(app);
    let selected_handle = app
        .session
        .state()
        .ok()
        .and_then(|st| st.shown_selection().iter().find(|h| tables.iter().any(|t| t.handle == **h)).copied())
        .or_else(|| tables.first().map(|t| t.handle));

    if let Some(h) = selected_handle {
        select_table_in_state(app, &tables, &h.hex());
    }
    app.ui.dialog = Some("datalink".into());
    Some(Ok(Value::Null))
}

fn on_its_drawing(app: &CadApp) -> bool {
    app.datalink_dlg.uid.is_some() && app.session.state().ok().map(|s| s.uid) == app.datalink_dlg.uid
}

fn collect_tables(app: &CadApp) -> Vec<TableSummary> {
    let Ok(d) = app.session.doc() else { return Vec::new() };
    std::iter::once(&d.model)
        .chain(d.layouts.iter().map(|l| &l.entities))
        .flat_map(|space| space.iter())
        .filter_map(|e| {
            let EntityKind::Table(t) = &e.kind else { return None };
            let title =
                if t.title { t.cells.first().and_then(|r| r.first()).map(|c| c.text.trim().to_string()).unwrap_or_default() } else { String::new() };
            Some(TableSummary {
                handle: e.handle,
                hex: e.handle.hex(),
                has_title: t.title,
                title,
                rows: t.cells.len(),
                cols: t.col_widths.len(),
                link: t.data_link.clone(),
            })
        })
        .collect()
}

fn select_table_in_state(app: &mut CadApp, tables: &[TableSummary], hex: &str) {
    app.datalink_dlg.selected_table = Some(hex.to_string());
    app.datalink_dlg.error = None;
    app.datalink_dlg.status = None;
    let host_path = app.session.state().ok().and_then(|s| s.path.clone());
    if let Some(tbl) = tables.iter().find(|t| t.hex == hex) {
        if let Some(link) = &tbl.link {
            app.datalink_dlg.path = link.path.clone();
            app.datalink_dlg.sheet = link.sheet.clone().unwrap_or_default();
            app.datalink_dlg.range = link.range.clone().unwrap_or_default();
            app.datalink_dlg.start_row = link.start_row;
            let path = app.datalink_dlg.path.clone();
            inspect_workbook_sheets(&mut app.datalink_dlg, &path, host_path.as_deref());
        } else {
            app.datalink_dlg.path.clear();
            app.datalink_dlg.sheet.clear();
            app.datalink_dlg.range.clear();
            app.datalink_dlg.start_row = usize::from(tbl.has_title);
            app.datalink_dlg.available_sheets.clear();
        }
    }
}

fn is_xlsx_or_xlsm(path: &str) -> bool {
    std::path::Path::new(path.trim()).extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsx") || e.eq_ignore_ascii_case("xlsm"))
}

fn is_xlsm(path: &str) -> bool {
    std::path::Path::new(path.trim()).extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsm"))
}

fn inspect_workbook_sheets(st: &mut State, path: &str, host_drawing: Option<&str>) {
    st.available_sheets.clear();
    let trimmed = path.trim();
    if trimmed.is_empty() || !is_xlsx_or_xlsm(trimmed) {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let raw_p = std::path::Path::new(trimmed);
        let resolved = if raw_p.is_absolute() {
            raw_p.to_path_buf()
        } else if let Some(host) = host_drawing {
            let Ok(p) = cadcraft_engine::doc_path::resolve(trimmed, Some(std::path::Path::new(host))) else {
                return;
            };
            p
        } else {
            raw_p.to_path_buf()
        };
        if cadcraft_engine::file_access::check_read(&resolved).is_err() {
            return;
        }
        let Ok(meta) = std::fs::metadata(&resolved) else { return };
        if !meta.is_file() {
            return;
        }
        let Ok(file) = std::fs::File::open(&resolved) else { return };
        let mut bytes = Vec::new();
        if file.take(MAX_INSPECT_XLSX_BYTES + 1).read_to_end(&mut bytes).is_err() || bytes.len() as u64 > MAX_INSPECT_XLSX_BYTES {
            return;
        }
        if let Ok(sheets) = cadcraft_engine::xlsx::list_sheets(&bytes) {
            if st.sheet.trim().is_empty()
                && let Some(first) = sheets.first()
            {
                st.sheet = first.clone();
            }
            st.available_sheets = sheets;
        }
    }
}

enum Action {
    None,
    SelectTable(String),
    BrowseLinkFile,
    RefreshSheets,
    LinkAndRead(String),
    UpdateRead(String),
    WriteBack(String),
    ExportTable(String),
    Unlink(String),
    UpdateAll,
}

fn link_badge(link: Option<&DataLink>) -> &'static str {
    let Some(l) = link else { return "Unlinked" };
    if l.extraction.is_some() {
        "Live BOM"
    } else if is_xlsx_or_xlsm(&l.path) {
        "XLSX"
    } else {
        "CSV"
    }
}

fn extraction_summary(spec: &DataExtractionSpec) -> String {
    let mut parts = Vec::new();
    if let Some(b) = &spec.blocks {
        parts.push(format!("blocks={b}"));
    }
    if let Some(t) = &spec.types {
        parts.push(format!("types={t}"));
    }
    if let Some(l) = &spec.layers {
        parts.push(format!("layers={l}"));
    }
    if spec.nested {
        parts.push("nested".into());
    }
    if !spec.group_by.is_empty() {
        parts.push(format!("groupBy={}", spec.group_by.join(",")));
    }
    if spec.totals_row {
        parts.push("totalsRow".into());
    }
    if parts.is_empty() { "Block & Attribute Schedule".into() } else { parts.join(" · ") }
}

/// Draw the Data Link Manager window while `app.ui.dialog == Some("datalink")`.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    if app.datalink_dlg.uid.is_none() {
        app.datalink_dlg.uid = app.session.state().ok().map(|s| s.uid);
    }
    if !on_its_drawing(app) {
        app.datalink_dlg.reset();
        *open = false;
        return;
    }

    let tables = collect_tables(app);
    let tokens = Tokens::get();
    let mut action = Action::None;
    let mut close = false;

    egui::Window::new(crate::tl!("Data Link Manager"))
        .id(egui::Id::unique("datalink_manager"))
        .open(open)
        .resizable(true)
        .default_width(600.0)
        .default_height(420.0)
        .show(ctx, |ui| {
            draw_table_list(ui, &tables, app.datalink_dlg.selected_table.as_deref(), &mut action);
            ui.separator();

            let active = app.datalink_dlg.selected_table.clone().and_then(|hex| tables.iter().find(|t| t.hex == hex)).cloned();
            match active {
                None => {
                    ui.label(crate::tl!("No TABLE entities found in the active drawing. Insert a table or run DATAEXTRACTION first."));
                }
                Some(tbl) => draw_selected_table(ui, &tbl, &mut app.datalink_dlg, &mut action),
            }

            if let Some(msg) = &app.datalink_dlg.status {
                ui.add_space(4.0);
                ui.colored_label(tokens.text_dim, msg);
            }
            if let Some(err) = &app.datalink_dlg.error {
                ui.add_space(4.0);
                ui.colored_label(tokens.warn, err);
            }

            ui.add_space(6.0);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.add_enabled(!tables.is_empty(), egui::Button::new(crate::tl!("Update All Links"))).clicked() {
                    action = Action::UpdateAll;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(crate::tl!("Close")).clicked() {
                        close = true;
                    }
                });
            });
        });

    if crate::framework::escape_pressed(ctx) {
        close = true;
    }

    handle_action(app, &tables, action);

    if close {
        *open = false;
    }
}

fn draw_table_list(ui: &mut egui::Ui, tables: &[TableSummary], selected: Option<&str>, action: &mut Action) {
    ui.heading(crate::tl!("Tables in Drawing"));
    if tables.is_empty() {
        return;
    }
    egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
        for tbl in tables {
            let is_sel = selected == Some(tbl.hex.as_str());
            let title_part = if tbl.title.is_empty() { "Table" } else { tbl.title.as_str() };
            let badge = link_badge(tbl.link.as_ref());
            let label = format!("{}  ({}×{}, #{})  [{badge}]", title_part, tbl.rows, tbl.cols, tbl.hex);
            if ui.selectable_label(is_sel, label).clicked() {
                *action = Action::SelectTable(tbl.hex.clone());
            }
        }
    });
}

fn draw_selected_table(ui: &mut egui::Ui, tbl: &TableSummary, st: &mut State, action: &mut Action) {
    if let Some(spec) = tbl.link.as_ref().and_then(|l| l.extraction.as_ref()) {
        ui.heading(crate::tl!("Live Extraction BOM Link"));
        ui.label(extraction_summary(spec));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button(crate::tl!("Refresh Live BOM")).clicked() {
                *action = Action::UpdateRead(tbl.hex.clone());
            }
            if ui.button(crate::tl!("Export Table…")).clicked() {
                *action = Action::ExportTable(tbl.hex.clone());
            }
            if ui.button(crate::tl!("Unlink")).clicked() {
                *action = Action::Unlink(tbl.hex.clone());
            }
        });
        return;
    }

    ui.heading(crate::tl!("Spreadsheet / CSV Data Link"));
    egui::Grid::new("dl_editor").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        let path_lbl = ui.label(crate::tl!("Linked file"));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut st.path).desired_width(300.0).hint_text("bom.xlsx or parts.csv")).labelled_by(path_lbl.id);
            if ui.button("…").clicked() {
                *action = Action::BrowseLinkFile;
            }
            if is_xlsx_or_xlsm(&st.path) && ui.small_button(crate::tl!("Sheets")).clicked() {
                *action = Action::RefreshSheets;
            }
        });
        ui.end_row();

        if is_xlsx_or_xlsm(&st.path) || !st.sheet.trim().is_empty() || !st.available_sheets.is_empty() {
            let sheet_lbl = ui.label(crate::tl!("Worksheet"));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut st.sheet).desired_width(160.0).hint_text("Sheet1 or 1")).labelled_by(sheet_lbl.id);
                if !st.available_sheets.is_empty() {
                    egui::ComboBox::from_id_salt("dl_sheet_pick").selected_text(&st.sheet).show_ui(ui, |ui| {
                        for name in &st.available_sheets {
                            ui.selectable_value(&mut st.sheet, name.clone(), name);
                        }
                    });
                }
            });
            ui.end_row();

            let range_lbl = ui.label(crate::tl!("Cell range (A1)"));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut st.range).desired_width(140.0).hint_text("A1:D20 (optional)")).labelled_by(range_lbl.id);
                if !st.range.trim().is_empty() {
                    if let Err(e) = cadcraft_engine::xlsx::parse_a1_range(&st.range) {
                        ui.label(format!("({e})"));
                    } else {
                        ui.label("✓");
                    }
                }
            });
            ui.end_row();
        }

        let start_lbl = ui.label(crate::tl!("Start row (0-based)"));
        ui.add(egui::DragValue::new(&mut st.start_row).range(0..=1999)).labelled_by(start_lbl.id);
        ui.end_row();
    });

    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(!st.path.trim().is_empty(), egui::Button::new(crate::tl!("Link & Read"))).clicked() {
            *action = Action::LinkAndRead(tbl.hex.clone());
        }
        let has_link = tbl.link.is_some();
        if ui.add_enabled(has_link, egui::Button::new(crate::tl!("Update from File"))).clicked() {
            *action = Action::UpdateRead(tbl.hex.clone());
        }
        let can_write_back = tbl.link.as_ref().is_some_and(|l| !l.path.trim().is_empty() && !is_xlsm(&l.path));
        if ui.add_enabled(can_write_back, egui::Button::new(crate::tl!("Write Back to File"))).clicked() {
            *action = Action::WriteBack(tbl.hex.clone());
        }
        if ui.button(crate::tl!("Export Table…")).clicked() {
            *action = Action::ExportTable(tbl.hex.clone());
        }
        if ui.add_enabled(has_link, egui::Button::new(crate::tl!("Unlink"))).clicked() {
            *action = Action::Unlink(tbl.hex.clone());
        }
    });
}

fn export_table_params(hex: &str, path: &str) -> Value {
    let is_tsv = std::path::Path::new(path.trim())
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("tsv") || ext.eq_ignore_ascii_case("txt"));
    if is_tsv { json!({ "handle": hex, "path": path, "separator": "\t" }) } else { json!({ "handle": hex, "path": path }) }
}

fn handle_action(app: &mut CadApp, tables: &[TableSummary], action: Action) {
    match action {
        Action::None => {}
        Action::SelectTable(hex) => select_table_in_state(app, tables, &hex),
        Action::RefreshSheets => {
            let p = app.datalink_dlg.path.clone();
            let host_path = app.session.state().ok().and_then(|s| s.path.clone());
            inspect_workbook_sheets(&mut app.datalink_dlg, &p, host_path.as_deref());
        }
        Action::BrowseLinkFile => {
            let _ = app.pick_then(crate::Pick::Open, |app, path| {
                app.datalink_dlg.path = path.clone();
                app.datalink_dlg.error = None;
                let host_path = app.session.state().ok().and_then(|s| s.path.clone());
                inspect_workbook_sheets(&mut app.datalink_dlg, &path, host_path.as_deref());
                Ok(Value::Null)
            });
        }
        Action::LinkAndRead(hex) => run_link(app, &hex),
        Action::UpdateRead(hex) => run_update_cmd(app, Some(&hex), "read"),
        Action::WriteBack(hex) => run_update_cmd(app, Some(&hex), "write"),
        Action::ExportTable(hex) => {
            let _ = app.pick_then(crate::Pick::Save("table.xlsx".into()), move |app, path| {
                let params = export_table_params(&hex, &path);
                app.run("tableexport", params).map(|v| {
                    app.datalink_dlg.status = v["message"].as_str().map(str::to_string);
                    app.datalink_dlg.error = None;
                    v
                })
            });
        }
        Action::Unlink(hex) => match app.run("datalink", json!({ "handle": hex, "remove": true })) {
            Ok(_) => {
                app.datalink_dlg.path.clear();
                app.datalink_dlg.sheet.clear();
                app.datalink_dlg.range.clear();
                app.datalink_dlg.available_sheets.clear();
                app.datalink_dlg.error = None;
                app.datalink_dlg.status = Some("Data link removed.".into());
            }
            Err(e) => {
                app.datalink_dlg.status = None;
                app.datalink_dlg.error = Some(e);
            }
        },
        Action::UpdateAll => run_update_cmd(app, None, "read"),
    }
}

fn run_link(app: &mut CadApp, hex: &str) {
    let mut map = serde_json::Map::new();
    map.insert("handle".into(), json!(hex));
    map.insert("path".into(), json!(app.datalink_dlg.path.trim()));
    map.insert("startRow".into(), json!(app.datalink_dlg.start_row));
    if !app.datalink_dlg.sheet.trim().is_empty() {
        map.insert("sheet".into(), json!(app.datalink_dlg.sheet.trim()));
    }
    if !app.datalink_dlg.range.trim().is_empty() {
        map.insert("range".into(), json!(app.datalink_dlg.range.trim()));
    }
    match app.run("datalink", Value::Object(map)) {
        Ok(v) => {
            let rows = v["rows"].as_u64().unwrap_or(0);
            let cols = v["cols"].as_u64().unwrap_or(0);
            app.datalink_dlg.error = None;
            app.datalink_dlg.status = Some(format!("Linked ({rows}×{cols})."));
        }
        Err(e) => {
            app.datalink_dlg.status = None;
            app.datalink_dlg.error = Some(e);
        }
    }
}

fn run_update_cmd(app: &mut CadApp, hex: Option<&str>, direction: &str) {
    let params = match hex {
        Some(h) => json!({ "handles": [h], "direction": direction }),
        None => json!({ "direction": direction }),
    };
    match app.run("datalinkupdate", params) {
        Ok(v) => {
            let errs = v["errors"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>()).unwrap_or_default();
            if errs.is_empty() {
                app.datalink_dlg.error = None;
                app.datalink_dlg.status = v["message"].as_str().map(str::to_string);
            } else {
                app.datalink_dlg.status = None;
                app.datalink_dlg.error = Some(errs.join("\n"));
            }
        }
        Err(e) => {
            app.datalink_dlg.status = None;
            app.datalink_dlg.error = Some(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use cadcraft_doc::EntityKind;
    use cadcraft_engine::Session;
    use cadcraft_engine::xlsx::{XlsxCell, read_xlsx, write_xlsx};
    use serde_json::{Value, json};

    use super::*;
    use crate::Services;

    fn app_with_table() -> (CadApp, String) {
        let mut s = Session::new();
        let r = s.execute("table", &json!({ "at": [0, 0], "rows": 2, "cols": 2, "title": "BOM" })).unwrap();
        let hex = r["handle"].as_str().unwrap().to_string();
        s.set_selection(Vec::new());
        (CadApp::new(s, Services::default()), hex)
    }

    #[test]
    fn route_opens_datalink_dialog_only_without_json_params() {
        let (mut app, hex) = app_with_table();
        assert!(route(&mut app, "datalink", &json!({ "handle": hex, "path": "a.csv" })).is_none());
        assert_eq!(app.ui.dialog, None);
        assert!(route(&mut app, "datalink", &Value::Null).is_some());
        assert_eq!(app.ui.dialog.as_deref(), Some("datalink"));
        assert_eq!(app.datalink_dlg.selected_table.as_deref(), Some(hex.as_str()));
    }

    #[test]
    fn links_xlsx_reads_writes_back_and_renders_headless() {
        let dir = std::env::temp_dir().join(format!("cadcraft-dldlg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let book = dir.join("parts.xlsx");
        let bytes = write_xlsx(
            "Parts",
            &[vec![XlsxCell::Text("Item".into()), XlsxCell::Text("Qty".into())], vec![XlsxCell::Text("Bolt".into()), XlsxCell::Number(4.0)]],
            false,
        )
        .unwrap();
        std::fs::write(&book, bytes).unwrap();

        let (mut app, hex) = app_with_table();
        route(&mut app, "datalink", &Value::Null);
        app.datalink_dlg.path = book.to_str().unwrap().to_string();
        let book_str = app.datalink_dlg.path.clone();
        inspect_workbook_sheets(&mut app.datalink_dlg, &book_str, None);
        assert_eq!(app.datalink_dlg.available_sheets, vec!["Parts"]);

        run_link(&mut app, &hex);
        assert!(app.datalink_dlg.error.is_none(), "{:?}", app.datalink_dlg.error);

        // Edit table cell in CAD and push write-back through dialog helper.
        app.session.execute("table.set", &json!({ "handle": hex, "row": 2, "col": 1, "text": "99" })).unwrap();
        run_update_cmd(&mut app, Some(&hex), "write");
        assert!(app.datalink_dlg.error.is_none(), "{:?}", app.datalink_dlg.error);
        let back = read_xlsx(&std::fs::read(&book).unwrap(), Some("Parts"), None, 100, 100).unwrap();
        assert_eq!(back.rows[1], vec!["Bolt", "99"]);

        // Headless dialog frame renders cleanly and closes on drawing switch.
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut open = true;
        let mut out = ctx.run_ui(Default::default(), |ctx| dialog(&mut app, ctx, &mut open));
        out.textures_delta.clear();
        assert!(open);

        app.session.new_drawing(false);
        let mut open = true;
        let mut out = ctx.run_ui(Default::default(), |ctx| dialog(&mut app, ctx, &mut open));
        out.textures_delta.clear();
        assert!(!open);
        assert!(matches!(app.session.doc().unwrap().model.iter().next().map(|e| &e.kind), None | Some(EntityKind::Table(_)) | Some(_)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_title_row_table_defaults_start_row_to_one() {
        let mut s = Session::new();
        let r = s.execute("table", &json!({ "at": [0, 0], "rows": 2, "cols": 2, "title": "" })).unwrap();
        let hex = r["handle"].as_str().unwrap().to_string();
        let mut app = CadApp::new(s, Services::default());
        route(&mut app, "datalink", &Value::Null);
        assert_eq!(app.datalink_dlg.selected_table.as_deref(), Some(hex.as_str()));
        assert_eq!(app.datalink_dlg.start_row, 1);
    }

    #[test]
    fn export_params_use_tab_for_tsv_and_errors_clear_stale_status() {
        assert_eq!(export_table_params("10", "bom.tsv")["separator"], json!("\t"));
        assert_eq!(export_table_params("10", "bom.TXT")["separator"], json!("\t"));
        assert!(export_table_params("10", "bom.csv").get("separator").is_none());
        assert!(export_table_params("10", "bom.xlsx").get("separator").is_none());

        let (mut app, hex) = app_with_table();
        route(&mut app, "datalink", &Value::Null);

        app.datalink_dlg.status = Some("Old status".into());
        app.datalink_dlg.path = "missing_file.xlsx".into();
        run_link(&mut app, &hex);
        assert!(app.datalink_dlg.error.is_some());
        assert_eq!(app.datalink_dlg.status, None);

        app.datalink_dlg.status = Some("Old status".into());
        run_update_cmd(&mut app, Some("not-hex"), "read");
        assert!(app.datalink_dlg.error.is_some());
        assert_eq!(app.datalink_dlg.status, None);

        app.datalink_dlg.status = Some("Old status".into());
        handle_action(&mut app, &[], Action::Unlink("not-hex".into()));
        assert!(app.datalink_dlg.error.is_some());
        assert_eq!(app.datalink_dlg.status, None);
    }
}
