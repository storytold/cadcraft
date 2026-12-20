//! Interactive eTransmit (`ETRANSMIT`) dialog: inspects dependencies, lets the user configure
//! path layout, xref binding, included assets, transmittal notes, and destination `.zip`/folder,
//! and writes the transmittal package.

use std::path::Path;

use egui::vec2;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::theme::Tokens;
use crate::{CadApp, Pick};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DepItem {
    pub kind: String,
    pub stored_path: String,
    #[serde(default)]
    pub archive_path: Option<String>,
    pub status: String,
    #[serde(default)]
    pub bytes: Option<usize>,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectSummary {
    pub total: usize,
    pub found: usize,
    pub missing: usize,
    pub refused: usize,
    pub total_bytes: usize,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InspectResponse {
    #[serde(default)]
    drawing: String,
    #[serde(default)]
    files: Vec<DepItem>,
    #[serde(default)]
    summary: InspectSummary,
    #[serde(default)]
    report: String,
}

/// Persistent UI state for the eTransmit dialog.
pub struct State {
    pub uid: Option<u64>,
    pub instance_id: u64,
    pub drawing: String,
    pub format: String,
    pub path_mode: String,
    pub bind_xrefs: String,
    pub purge: bool,
    pub include_fonts: bool,
    pub include_plot_styles: bool,
    pub include_data_links: bool,
    pub overwrite: bool,
    pub notes: String,
    pub out_path: String,
    pub files: Vec<DepItem>,
    pub summary: Option<InspectSummary>,
    pub report: String,
    pub notice: Option<String>,
    pub error: Option<String>,
    missing_dest_error: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            uid: None,
            instance_id: 0,
            drawing: String::new(),
            format: "zip".into(),
            path_mode: "organized".into(),
            bind_xrefs: "none".into(),
            purge: false,
            include_fonts: true,
            include_plot_styles: true,
            include_data_links: true,
            overwrite: true,
            notes: String::new(),
            out_path: String::new(),
            files: Vec::new(),
            summary: None,
            report: String::new(),
            notice: None,
            error: None,
            missing_dest_error: false,
        }
    }
}

/// Route parameterless `ETRANSMIT` invocations to this dialog.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id != "etransmit" || !params.is_null() {
        return None;
    }
    open_dialog(app);
    Some(Ok(Value::Null))
}

fn open_dialog(app: &mut CadApp) {
    let uid = app.session.state().ok().map(|s| s.uid);
    let suggested = default_archive_name(app);
    let next_inst = app.etransmitdlg.instance_id.wrapping_add(1);
    app.etransmitdlg = State { uid, instance_id: next_inst, out_path: suggested, ..Default::default() };
    refresh_inspect(app);
    app.ui.dialog = Some("etransmit".into());
}

fn default_archive_name(app: &CadApp) -> String {
    let path_opt = app.session.state().ok().and_then(|s| s.path.clone());
    match path_opt {
        Some(p) => {
            let pb = Path::new(&p);
            let stem = pb.file_stem().and_then(|s| s.to_str()).filter(|s| !s.is_empty()).unwrap_or("drawing");
            let name = format!("{stem}-etransmit.zip");
            pb.parent().map(|d| d.join(&name).to_string_lossy().into_owned()).unwrap_or(name)
        }
        None => "drawing-etransmit.zip".into(),
    }
}

fn on_its_drawing(app: &CadApp) -> bool {
    app.etransmitdlg.uid.is_some() && app.etransmitdlg.uid == app.session.state().ok().map(|s| s.uid)
}

fn refresh_inspect(app: &mut CadApp) {
    let payload = json!({
        "pathMode": app.etransmitdlg.path_mode,
        "bindXrefs": app.etransmitdlg.bind_xrefs,
        "purge": app.etransmitdlg.purge,
        "includeFonts": app.etransmitdlg.include_fonts,
        "includePlotStyles": app.etransmitdlg.include_plot_styles,
        "includeDataLinks": app.etransmitdlg.include_data_links,
        "notes": (!app.etransmitdlg.notes.trim().is_empty()).then(|| app.etransmitdlg.notes.trim()),
    });
    match app.run("etransmit.inspect", payload) {
        Ok(val) => match serde_json::from_value::<InspectResponse>(val) {
            Ok(parsed) => {
                app.etransmitdlg.drawing = parsed.drawing;
                app.etransmitdlg.files = parsed.files;
                app.etransmitdlg.summary = Some(parsed.summary);
                app.etransmitdlg.report = parsed.report;
                app.etransmitdlg.error = None;
                app.etransmitdlg.missing_dest_error = false;
            }
            Err(e) => {
                app.etransmitdlg.error = Some(e.to_string());
                app.etransmitdlg.missing_dest_error = false;
            }
        },
        Err(e) => {
            app.etransmitdlg.error = Some(e);
            app.etransmitdlg.missing_dest_error = false;
        }
    }
}

fn run_package(app: &mut CadApp) {
    app.etransmitdlg.notice = None;
    let out = app.etransmitdlg.out_path.trim().to_string();
    if out.is_empty() && cadcraft_engine::cmd::file::deliver().is_none() {
        app.etransmitdlg.error = Some("Choose an output file path or folder for the transmittal package.".into());
        app.etransmitdlg.missing_dest_error = true;
        return;
    }
    app.etransmitdlg.missing_dest_error = false;
    let payload = json!({
        "path": (!out.is_empty()).then_some(out.as_str()),
        "format": app.etransmitdlg.format,
        "pathMode": app.etransmitdlg.path_mode,
        "bindXrefs": app.etransmitdlg.bind_xrefs,
        "purge": app.etransmitdlg.purge,
        "includeFonts": app.etransmitdlg.include_fonts,
        "includePlotStyles": app.etransmitdlg.include_plot_styles,
        "includeDataLinks": app.etransmitdlg.include_data_links,
        "overwrite": app.etransmitdlg.overwrite,
        "notes": (!app.etransmitdlg.notes.trim().is_empty()).then(|| app.etransmitdlg.notes.trim()),
    });
    match app.run("etransmit", payload) {
        Ok(val) => {
            let found = val.get("summary").and_then(|s| s.get("found")).and_then(Value::as_u64).unwrap_or(0);
            let dest = val.get("path").and_then(Value::as_str).unwrap_or("browser download");
            app.etransmitdlg.notice = Some(format!("Packaged {found} file(s) to {dest}."));
            app.etransmitdlg.error = None;
        }
        Err(e) => {
            app.etransmitdlg.error = Some(e);
            app.etransmitdlg.notice = None;
        }
    }
}

pub(crate) fn sync_out_path_for_format(out_path: &mut String, format: &str) {
    let trimmed = out_path.trim_end();
    if format == "folder" {
        let b = trimmed.as_bytes();
        if b.len() >= 4 && b[b.len() - 4..].eq_ignore_ascii_case(b".zip") {
            let keep = trimmed.len() - 4;
            *out_path = trimmed[..keep].to_string();
        }
    } else if format == "zip" && !trimmed.is_empty() && !trimmed.to_ascii_lowercase().ends_with(".zip") {
        *out_path = format!("{trimmed}.zip");
    }
}

fn folder_seed(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let pb = Path::new(trimmed);
    if pb.is_dir() {
        return trimmed.to_string();
    }
    pb.parent().filter(|p| !p.as_os_str().is_empty()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Render the eTransmit dialog.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    if !on_its_drawing(app) || crate::framework::escape_pressed(ctx) {
        *open = false;
        return;
    }
    let mut pick_dest = false;
    let mut do_refresh = false;
    let mut do_package = false;
    let mut close_clicked = false;

    egui::Window::new(crate::tl!("Create Transmittal (eTransmit)"))
        .id(egui::Id::unique("etransmit"))
        .open(open)
        .resizable(true)
        .min_width(620.0)
        .show(ctx, |ui| {
            ui.set_min_width(620.0);
            show_options(ui, &mut app.etransmitdlg, &mut do_refresh);
            ui.add_space(4.0);
            show_file_tree(ui, &app.etransmitdlg);
            ui.add_space(6.0);
            let notes_lbl = ui.label(crate::tl!("Transmittal notes:"));
            ui.add(egui::TextEdit::multiline(&mut app.etransmitdlg.notes).desired_rows(2).desired_width(590.0)).labelled_by(notes_lbl.id);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let path_lbl = ui.label(crate::tl!("Output path:"));
                ui.add(egui::TextEdit::singleline(&mut app.etransmitdlg.out_path).desired_width(360.0)).labelled_by(path_lbl.id);
                if ui.button(crate::tl!("Browse...")).clicked() {
                    pick_dest = true;
                }
            });
            show_feedback(ui, app.etransmitdlg.error.as_deref(), app.etransmitdlg.notice.as_deref());
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(crate::tl!("Refresh")).clicked() {
                    do_refresh = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_sized(vec2(96.0, 26.0), egui::Button::new(crate::tl!("Package"))).clicked() {
                        do_package = true;
                    }
                    if ui.add_sized(vec2(88.0, 26.0), egui::Button::new(crate::tl!("Close"))).clicked() {
                        close_clicked = true;
                    }
                });
            });
        });

    if close_clicked {
        *open = false;
    }
    if do_refresh {
        refresh_inspect(app);
    }
    if do_package {
        run_package(app);
    }
    if pick_dest {
        let req_inst = app.etransmitdlg.instance_id;
        let req_format = app.etransmitdlg.format.clone();
        let is_folder = req_format == "folder";
        let pick = if is_folder {
            Pick::Folder(folder_seed(&app.etransmitdlg.out_path))
        } else {
            let suggested = if app.etransmitdlg.out_path.trim().is_empty() { "transmittal.zip".into() } else { app.etransmitdlg.out_path.clone() };
            Pick::Save(suggested)
        };
        if app
            .pick_then(pick, move |app, path| {
                if app.ui.dialog.as_deref() == Some("etransmit") && app.etransmitdlg.instance_id == req_inst && app.etransmitdlg.format == req_format
                {
                    app.etransmitdlg.out_path = path;
                    if app.etransmitdlg.missing_dest_error {
                        app.etransmitdlg.error = None;
                        app.etransmitdlg.missing_dest_error = false;
                    }
                }
                Ok(Value::Null)
            })
            .is_none()
        {
            app.etransmitdlg.error = Some(
                if is_folder { "Folder picker is not available in this environment." } else { "File picker is not available in this environment." }
                    .into(),
            );
            app.etransmitdlg.missing_dest_error = false;
            app.etransmitdlg.notice = None;
        }
    }
}

fn show_options(ui: &mut egui::Ui, st: &mut State, do_refresh: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(crate::tl!("Format:"));
        let prev_format = st.format.clone();
        egui::ComboBox::from_id_salt("etx_format").selected_text(&st.format).show_ui(ui, |ui| {
            ui.selectable_value(&mut st.format, "zip".into(), "zip");
            ui.selectable_value(&mut st.format, "folder".into(), "folder");
        });
        if prev_format != st.format {
            sync_out_path_for_format(&mut st.out_path, &st.format);
        }
        ui.label(crate::tl!("Path mode:"));
        let prev_mode = st.path_mode.clone();
        egui::ComboBox::from_id_salt("etx_path_mode").selected_text(&st.path_mode).show_ui(ui, |ui| {
            ui.selectable_value(&mut st.path_mode, "organized".into(), "organized");
            ui.selectable_value(&mut st.path_mode, "flat".into(), "flat");
            ui.selectable_value(&mut st.path_mode, "keep".into(), "keep");
        });
        ui.label(crate::tl!("Xrefs:"));
        let prev_bind = st.bind_xrefs.clone();
        egui::ComboBox::from_id_salt("etx_bind").selected_text(&st.bind_xrefs).show_ui(ui, |ui| {
            ui.selectable_value(&mut st.bind_xrefs, "none".into(), "none");
            ui.selectable_value(&mut st.bind_xrefs, "bind".into(), "bind");
            ui.selectable_value(&mut st.bind_xrefs, "insert".into(), "insert");
        });
        if prev_mode != st.path_mode || prev_bind != st.bind_xrefs {
            *do_refresh = true;
        }
    });
    ui.horizontal_wrapped(|ui| {
        let f_changed = ui.checkbox(&mut st.include_fonts, crate::tl!("Include fonts")).changed();
        let p_changed = ui.checkbox(&mut st.include_plot_styles, crate::tl!("Include plot styles")).changed();
        let d_changed = ui.checkbox(&mut st.include_data_links, crate::tl!("Include data links")).changed();
        let purge_changed = ui.checkbox(&mut st.purge, crate::tl!("Purge unused")).changed();
        ui.checkbox(&mut st.overwrite, crate::tl!("Overwrite existing"));
        if f_changed || p_changed || d_changed || purge_changed {
            *do_refresh = true;
        }
    });
}

fn show_file_tree(ui: &mut egui::Ui, st: &State) {
    let t = Tokens::get();
    if let Some(sum) = &st.summary {
        ui.colored_label(
            t.text_dim,
            format!("Files: {} total ({} found, {} missing, {} refused, {} B)", sum.total, sum.found, sum.missing, sum.refused, sum.total_bytes),
        );
    }
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_min_width(590.0);
        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
            egui::Grid::new("etx_files_grid").num_columns(4).striped(true).show(ui, |ui| {
                ui.strong(crate::tl!("Type"));
                ui.strong(crate::tl!("Source"));
                ui.strong(crate::tl!("Archive Path"));
                ui.strong(crate::tl!("Status"));
                ui.end_row();
                for f in &st.files {
                    ui.label(&f.kind);
                    ui.label(&f.stored_path);
                    ui.label(f.archive_path.as_deref().unwrap_or("-"));
                    let status = if let Some(b) = f.bytes { format!("{} ({b} B)", f.status) } else { f.status.clone() };
                    if f.status == "found" {
                        ui.label(status);
                    } else {
                        ui.colored_label(t.warn, status);
                    }
                    ui.end_row();
                }
            });
        });
    });
}

fn show_feedback(ui: &mut egui::Ui, error: Option<&str>, notice: Option<&str>) {
    let t = Tokens::get();
    if let Some(err) = error {
        ui.colored_label(t.warn, err);
    }
    if let Some(msg) = notice {
        ui.colored_label(t.text_dim, msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Services, menus};
    use cadcraft_engine::{Session, cmd::file::IoHooks};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempDir(PathBuf);

    impl std::ops::Deref for TempDir {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn test_dir(tag: &str) -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("cadcraft-etxdlg-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).expect("mkdir");
        TempDir(dir)
    }

    fn test_app() -> CadApp {
        cadcraft_engine::cmd::file::set_io(IoHooks {
            read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
            write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
            plot: None,
        });
        let mut s = Session::new();
        let _ = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] }));
        CadApp::new(s, Services::default())
    }

    #[test]
    fn route_inspects_packages_zip_and_renders_headless() {
        let dir = test_dir("pkg");
        let mut app = test_app();
        assert!(route(&mut app, "etransmit", &json!({ "format": "zip" })).is_none());

        assert!(menus::run_ui_command(&mut app, "etransmit", &Value::Null).is_some());
        assert_eq!(app.ui.dialog.as_deref(), Some("etransmit"));
        assert!(!app.etransmitdlg.files.is_empty());

        // Blank path with no delivery hook reports an actionable error instead of false success.
        app.etransmitdlg.out_path.clear();
        run_package(&mut app);
        assert!(app.etransmitdlg.error.is_some());
        assert!(app.etransmitdlg.notice.is_none());

        let zip_path = dir.join("out.zip");
        app.etransmitdlg.out_path = zip_path.to_string_lossy().into_owned();
        run_package(&mut app);
        assert!(app.etransmitdlg.error.is_none());
        assert!(zip_path.is_file());

        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut open = true;
        let mut out = ctx.run_ui(Default::default(), |ctx| dialog(&mut app, ctx, &mut open));
        out.textures_delta.clear();
        assert!(open);

        app.session.new_drawing(false);
        let mut open2 = true;
        let mut out2 = ctx.run_ui(Default::default(), |ctx| dialog(&mut app, ctx, &mut open2));
        out2.textures_delta.clear();
        assert!(!open2);

        let mut p = "plan-etransmit.zip".to_string();
        sync_out_path_for_format(&mut p, "folder");
        assert_eq!(p, "plan-etransmit");
        sync_out_path_for_format(&mut p, "zip");
        assert_eq!(p, "plan-etransmit.zip");
    }
}
