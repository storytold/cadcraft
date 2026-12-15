//! Interactive Sheet Set Manager (`SHEETSET` / `SSM`) dialog for organizing `.cset` projects,
//! subsets, drawings/sheets, custom properties, batch PDF publishing, attribute sync, and multi-sheet
//! eTransmit packaging.

use std::path::Path;

use egui::vec2;
use serde_json::{Value, json};

use crate::theme::Tokens;
use crate::{CadApp, Pick};

/// Persistent UI state for the Sheet Set Manager dialog.
pub struct State {
    pub new_name: String,
    pub subset_name: String,
    pub selected_subset: Option<String>,
    pub selected_sheet: Option<String>,
    pub renum_prefix: String,
    pub renum_start: String,
    pub prop_name: String,
    pub prop_value: String,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub(crate) pending_discard: Option<(u64, PendingDiscard)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingDiscard {
    OpenCset,
    OpenCsetPath(String),
    CloseSet,
    NewSet(String),
}

impl Default for State {
    fn default() -> Self {
        Self {
            new_name: "Project Sheet Set".into(),
            subset_name: "Architectural".into(),
            selected_subset: None,
            selected_sheet: None,
            renum_prefix: "A-".into(),
            renum_start: "101".into(),
            prop_name: "PROJECT_NO".into(),
            prop_value: String::new(),
            notice: None,
            error: None,
            pending_discard: None,
        }
    }
}

enum PostAction {
    OpenCset,
    SaveCsetAs,
    AddSheet,
    PublishPdfs,
    PackageEtransmit,
    OpenSheetDrawing(String),
}

/// Route parameterless `SHEETSET` / `SSM` invocations to this dialog.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if !matches!(id, "sheetset" | "ssm") || !params.is_null() {
        return None;
    }
    app.sheetsetdlg.error = None;
    app.ui.dialog = Some("sheetset".into());
    Some(Ok(Value::Null))
}

/// Render the Sheet Set Manager dialog. Note: unlike single-drawing dialogs, the Sheet Set
/// Manager persists across open drawings until closed explicitly or with Escape.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    if crate::framework::escape_pressed(ctx) {
        *open = false;
        return;
    }
    let mut action: Option<PostAction> = None;
    let mut close_clicked = false;
    let mut cmd_to_run: Option<(&'static str, Value, &'static str)> = None;
    let mut discard_req: Option<PendingDiscard> = None;
    let mut resolve_discard: Option<(bool, u64, PendingDiscard)> = None;

    egui::Window::new(crate::tl!("Sheet Set Manager")).id(egui::Id::unique("sheetset")).open(open).resizable(true).min_width(680.0).show(ctx, |ui| {
        ui.set_min_width(680.0);
        show_toolbar(app, ui, &mut action, &mut cmd_to_run, &mut discard_req);
        if let Some((expected_rev, pending)) = app.sheetsetdlg.pending_discard.clone() {
            show_discard_prompt(app, ui, expected_rev, pending, &mut resolve_discard);
        }
        ui.separator();
        if app.session.sheet_set.is_some() {
            show_active_set(app, ui, &mut action, &mut cmd_to_run);
        } else {
            show_empty_state(app, ui, &mut discard_req);
        }
        show_feedback(ui, app.sheetsetdlg.error.as_deref(), app.sheetsetdlg.notice.as_deref());
        ui.separator();
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_sized(vec2(88.0, 26.0), egui::Button::new(crate::tl!("Close"))).clicked() {
                    close_clicked = true;
                }
            });
        });
    });

    if close_clicked {
        *open = false;
    }
    if let Some((_tag, payload, msg)) = cmd_to_run {
        exec_sheetset(app, payload, msg);
    }
    if let Some(req) = discard_req {
        request_destructive(app, req);
    }
    if let Some((save_first, expected_rev, pending)) = resolve_discard {
        finish_discard_prompt(app, save_first, expected_rev, pending);
    }
    if let Some(act) = action {
        handle_post_action(app, act);
    }
}

fn show_toolbar(
    app: &CadApp,
    ui: &mut egui::Ui,
    action: &mut Option<PostAction>,
    cmd_to_run: &mut Option<(&'static str, Value, &'static str)>,
    discard_req: &mut Option<PendingDiscard>,
) {
    let has_set = app.session.sheet_set.is_some();
    let has_path = app.session.sheet_set.as_ref().is_some_and(|s| s.file_path.is_some());
    ui.horizontal(|ui| {
        if ui.button(crate::tl!("Open .cset...")).clicked() {
            *discard_req = Some(PendingDiscard::OpenCset);
        }
        if ui.add_enabled(has_set && has_path, egui::Button::new(crate::tl!("Save"))).clicked() {
            *cmd_to_run = Some(("save", json!({ "action": "save" }), "Saved sheet set."));
        }
        if ui.add_enabled(has_set, egui::Button::new(crate::tl!("Save As..."))).clicked() {
            *action = Some(PostAction::SaveCsetAs);
        }
        if ui.add_enabled(has_set, egui::Button::new(crate::tl!("Close Set"))).clicked() {
            *discard_req = Some(PendingDiscard::CloseSet);
        }
    });
}

fn show_discard_prompt(
    app: &mut CadApp,
    ui: &mut egui::Ui,
    expected_rev: u64,
    pending: PendingDiscard,
    resolve: &mut Option<(bool, u64, PendingDiscard)>,
) {
    let t = Tokens::get();
    let has_path = app.session.sheet_set.as_ref().is_some_and(|s| s.file_path.is_some());
    ui.add_space(4.0);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(t.warn, crate::tl!("The open sheet set has unsaved changes. Discard them?"));
            if ui.add_enabled(has_path, egui::Button::new(crate::tl!("Save & Continue"))).clicked() {
                *resolve = Some((true, expected_rev, pending.clone()));
            }
            if ui.button(crate::tl!("Discard")).clicked() {
                *resolve = Some((false, expected_rev, pending));
            }
            if ui.button(crate::tl!("Cancel")).clicked() {
                app.sheetsetdlg.pending_discard = None;
            }
        });
    });
}

fn show_empty_state(app: &mut CadApp, ui: &mut egui::Ui, discard_req: &mut Option<PendingDiscard>) {
    let t = Tokens::get();
    ui.colored_label(t.text_dim, crate::tl!("No sheet set is open. Create a new sheet set or open an existing .cset file."));
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let name_lbl = ui.label(crate::tl!("Name:"));
        ui.add(egui::TextEdit::singleline(&mut app.sheetsetdlg.new_name).desired_width(240.0)).labelled_by(name_lbl.id);
        if ui.button(crate::tl!("New Sheet Set")).clicked() {
            let name = app.sheetsetdlg.new_name.trim().to_string();
            *discard_req = Some(PendingDiscard::NewSet(name));
        }
        if ui.button(crate::tl!("Open...")).clicked() {
            *discard_req = Some(PendingDiscard::OpenCset);
        }
    });
}

fn show_active_set(
    app: &mut CadApp,
    ui: &mut egui::Ui,
    action: &mut Option<PostAction>,
    cmd_to_run: &mut Option<(&'static str, Value, &'static str)>,
) {
    let t = Tokens::get();
    let Some(st) = app.session.sheet_set.as_ref() else { return };
    let data = &st.data;
    let dlg = &mut app.sheetsetdlg;
    let dirty_mark = if st.dirty { " *" } else { "" };
    let path_str = st.file_path.as_deref().unwrap_or("(unsaved)");
    ui.heading(format!("{}{dirty_mark}", data.name));
    ui.colored_label(t.text_dim, format!("File: {path_str} | Subsets: {} | Sheets: {}", data.subsets.len(), data.sheets.len()));
    ui.add_space(4.0);

    ui.columns(2, |cols| {
        show_subset_column(data, &mut cols[0], dlg, cmd_to_run);
        show_sheet_column(data, &mut cols[1], dlg, action, cmd_to_run);
    });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(crate::tl!("Custom property:"));
        let prop_name_lbl = ui.label(crate::tl!("Property name:"));
        ui.add(egui::TextEdit::singleline(&mut dlg.prop_name).desired_width(120.0)).labelled_by(prop_name_lbl.id);
        let prop_val_lbl = ui.label(crate::tl!("Property value:"));
        ui.add(egui::TextEdit::singleline(&mut dlg.prop_value).desired_width(130.0)).labelled_by(prop_val_lbl.id);
        if ui.button(crate::tl!("Set Property")).clicked() {
            let name = dlg.prop_name.trim().to_string();
            let val = dlg.prop_value.trim().to_string();
            *cmd_to_run = Some(("setProperty", json!({ "action": "setProperty", "name": name, "value": val }), "Updated sheet set property."));
        }
    });
    if !data.properties.is_empty() {
        let pairs: Vec<String> = data.properties.iter().map(|(k, v)| format!("{k}={v}")).collect();
        ui.colored_label(t.text_dim, format!("Properties: {}", pairs.join(", ")));
    }

    ui.add_space(4.0);
    let has_sheets = !data.sheets.is_empty();
    ui.horizontal(|ui| {
        if ui.add_enabled(has_sheets, egui::Button::new(crate::tl!("Sync Attributes"))).clicked() {
            *cmd_to_run = Some(("syncAttributes", json!({ "action": "syncAttributes" }), "Synchronized title-block attributes."));
        }
        if ui.add_enabled(has_sheets, egui::Button::new(crate::tl!("Publish PDFs..."))).clicked() {
            *action = Some(PostAction::PublishPdfs);
        }
        if ui.add_enabled(has_sheets, egui::Button::new(crate::tl!("eTransmit Set..."))).clicked() {
            *action = Some(PostAction::PackageEtransmit);
        }
    });
}

fn show_subset_column(
    set: &cadcraft_engine::cmd::sheetset::SheetSet,
    ui: &mut egui::Ui,
    dlg: &mut State,
    cmd_to_run: &mut Option<(&'static str, Value, &'static str)>,
) {
    ui.strong(crate::tl!("Subsets"));
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_min_height(150.0);
        egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
            if ui.selectable_label(dlg.selected_subset.is_none(), crate::tl!("(All Sheets)")).clicked() {
                dlg.selected_subset = None;
            }
            for sub in &set.subsets {
                let selected = dlg.selected_subset.as_deref() == Some(sub.id.as_str());
                if ui.selectable_label(selected, &sub.name).clicked() {
                    dlg.selected_subset = Some(sub.id.clone());
                }
            }
        });
    });
    ui.horizontal(|ui| {
        let sub_lbl = ui.label(crate::tl!("Subset name:"));
        ui.add(egui::TextEdit::singleline(&mut dlg.subset_name).desired_width(110.0)).labelled_by(sub_lbl.id);
        if ui.button(crate::tl!("Add Subset")).clicked() {
            *cmd_to_run = Some(("addSubset", json!({ "action": "addSubset", "name": dlg.subset_name.trim() }), "Added subset."));
        }
        if let Some(sid) = dlg.selected_subset.clone()
            && ui.button(crate::tl!("Remove")).clicked()
        {
            dlg.selected_subset = None;
            *cmd_to_run = Some(("removeSubset", json!({ "action": "removeSubset", "id": sid }), "Removed subset."));
        }
    });
}

fn show_sheet_column(
    set: &cadcraft_engine::cmd::sheetset::SheetSet,
    ui: &mut egui::Ui,
    dlg: &mut State,
    action: &mut Option<PostAction>,
    cmd_to_run: &mut Option<(&'static str, Value, &'static str)>,
) {
    ui.strong(crate::tl!("Sheets"));
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_min_height(150.0);
        egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
            for sh in &set.sheets {
                if let Some(filter) = &dlg.selected_subset
                    && sh.subset_id.as_ref() != Some(filter)
                {
                    continue;
                }
                let selected = dlg.selected_sheet.as_deref() == Some(sh.id.as_str());
                let label = format!("{} - {} ({})", sh.number, sh.title, display_name(&sh.drawing_path));
                if ui.selectable_label(selected, label).clicked() {
                    dlg.selected_sheet = Some(sh.id.clone());
                }
            }
        });
    });

    let visible: Vec<usize> = set
        .sheets
        .iter()
        .enumerate()
        .filter(|(_, s)| dlg.selected_subset.as_ref().is_none_or(|sid| s.subset_id.as_ref() == Some(sid)))
        .map(|(idx, _)| idx)
        .collect();
    let vis_pos = dlg.selected_sheet.as_deref().and_then(|id| visible.iter().position(|&idx| set.sheets.get(idx).is_some_and(|s| s.id == id)));
    ui.horizontal_wrapped(|ui| {
        if ui.button(crate::tl!("Add Sheet...")).clicked() {
            *action = Some(PostAction::AddSheet);
        }
        if let Some(vp) = vis_pos {
            let i = visible[vp];
            let sh = &set.sheets[i];
            if ui.button(crate::tl!("Open Drawing")).clicked() {
                *action = Some(PostAction::OpenSheetDrawing(sh.drawing_path.clone()));
            }
            if ui.add_enabled(vp > 0, egui::Button::new(crate::tl!("Up"))).clicked() && vp > 0 {
                let mut ids: Vec<String> = set.sheets.iter().map(|s| s.id.clone()).collect();
                ids.swap(i, visible[vp - 1]);
                *cmd_to_run = Some(("reorderSheets", json!({ "action": "reorderSheets", "ids": ids }), "Moved sheet up."));
            }
            if ui.add_enabled(vp + 1 < visible.len(), egui::Button::new(crate::tl!("Down"))).clicked() && vp + 1 < visible.len() {
                let mut ids: Vec<String> = set.sheets.iter().map(|s| s.id.clone()).collect();
                ids.swap(i, visible[vp + 1]);
                *cmd_to_run = Some(("reorderSheets", json!({ "action": "reorderSheets", "ids": ids }), "Moved sheet down."));
            }
            if ui.button(crate::tl!("Remove")).clicked() {
                let id = sh.id.clone();
                dlg.selected_sheet = None;
                *cmd_to_run = Some(("removeSheet", json!({ "action": "removeSheet", "id": id }), "Removed sheet."));
            }
        }
    });

    ui.horizontal(|ui| {
        let prefix_lbl = ui.label(crate::tl!("Prefix:"));
        ui.add(egui::TextEdit::singleline(&mut dlg.renum_prefix).desired_width(50.0)).labelled_by(prefix_lbl.id);
        let start_lbl = ui.label(crate::tl!("Start:"));
        ui.add(egui::TextEdit::singleline(&mut dlg.renum_start).desired_width(50.0)).labelled_by(start_lbl.id);
        if ui.button(crate::tl!("Renumber")).clicked() {
            match dlg.renum_start.trim().parse::<u64>() {
                Ok(start) => {
                    *cmd_to_run = Some((
                        "renumber",
                        json!({ "action": "renumber", "subsetId": dlg.selected_subset, "prefix": dlg.renum_prefix.trim(), "start": start }),
                        "Renumbered sheets.",
                    ));
                }
                Err(_) => {
                    dlg.error = Some("Start number must be a non-negative integer.".into());
                    dlg.notice = None;
                }
            }
        }
    });
}

fn sheet_set_rev(app: &CadApp) -> u64 {
    app.session.sheet_set.as_ref().map_or(0, |s| s.revision)
}

fn run_pick_open(app: &mut CadApp, pick: Pick, then: impl FnOnce(&mut CadApp, String) -> Result<Value, String> + 'static) {
    if app.pick_then_open(pick, then).is_none() {
        app.sheetsetdlg.error = Some("File picker is not available in this environment.".into());
        app.sheetsetdlg.notice = None;
    }
}

fn handle_post_action(app: &mut CadApp, act: PostAction) {
    match act {
        PostAction::OpenCset => {
            let start_rev = sheet_set_rev(app);
            run_pick_open(app, Pick::Open, move |app, path| {
                if app.session.sheet_set.as_ref().is_some_and(|s| s.dirty) && sheet_set_rev(app) != start_rev {
                    app.sheetsetdlg.pending_discard = Some((sheet_set_rev(app), PendingDiscard::OpenCsetPath(path)));
                    app.sheetsetdlg.notice = Some("Sheet set changed while file picker was open; confirm before opening.".into());
                    return Ok(Value::Null);
                }
                exec_sheetset(app, json!({ "action": "open", "path": path }), "Opened sheet set.");
                Ok(Value::Null)
            });
        }
        PostAction::SaveCsetAs => {
            let suggested = app.session.sheet_set.as_ref().map(|s| format!("{}.cset", s.data.name)).unwrap_or_else(|| "project.cset".into());
            run_pick_open(app, Pick::Save(suggested), |app, path| {
                exec_sheetset(app, json!({ "action": "save", "path": path, "overwrite": true }), "Saved sheet set.");
                Ok(Value::Null)
            });
        }
        PostAction::AddSheet => {
            let subset_id = app.sheetsetdlg.selected_subset.clone();
            run_pick_open(app, Pick::Open, move |app, path| {
                exec_sheetset(app, json!({ "action": "addSheet", "drawingPath": path, "subsetId": subset_id }), "Added sheet.");
                Ok(Value::Null)
            });
        }
        PostAction::PublishPdfs => run_pick_open(app, Pick::Save("sheetset-publish.pdf".into()), |app, path| {
            exec_sheetset(app, json!({ "action": "publish", "path": path }), "Published sheet set PDFs.");
            Ok(Value::Null)
        }),
        PostAction::PackageEtransmit => {
            let suggested =
                app.session.sheet_set.as_ref().map(|s| format!("{}-etransmit.zip", s.data.name)).unwrap_or_else(|| "sheetset-etransmit.zip".into());
            run_pick_open(app, Pick::Save(suggested), |app, path| {
                exec_sheetset(app, json!({ "action": "etransmit", "path": path, "overwrite": true }), "Packaged sheet set eTransmit.");
                Ok(Value::Null)
            });
        }
        PostAction::OpenSheetDrawing(raw) => {
            let resolved = resolve_sheet_ui_path(app, &raw);
            app.open_path(Path::new(&resolved));
        }
    }
}

fn resolve_sheet_ui_path(app: &CadApp, raw: &str) -> String {
    let p = Path::new(raw);
    if p.is_absolute() {
        return raw.to_string();
    }
    if let Some(st) = &app.session.sheet_set {
        let cset_dir = st.file_path.as_deref().and_then(|c| Path::new(c).parent());
        let base_dir = match (cset_dir, st.data.root_folder.as_deref()) {
            (Some(cdir), Some(rf)) => {
                let rfp = Path::new(rf);
                Some(if rfp.is_absolute() { rfp.to_path_buf() } else { cdir.join(rfp) })
            }
            (None, Some(rf)) => Some(std::path::PathBuf::from(rf)),
            (Some(cdir), None) => Some(cdir.to_path_buf()),
            (None, None) => None,
        };
        if let Some(dir) = base_dir {
            return dir.join(p).to_string_lossy().into_owned();
        }
    }
    raw.to_string()
}

fn request_destructive(app: &mut CadApp, req: PendingDiscard) {
    if app.session.sheet_set.as_ref().is_some_and(|s| s.dirty) {
        app.sheetsetdlg.pending_discard = Some((sheet_set_rev(app), req));
    } else {
        app.sheetsetdlg.pending_discard = None;
        run_discard(app, req);
    }
}

fn finish_discard_prompt(app: &mut CadApp, save_first: bool, expected_rev: u64, req: PendingDiscard) {
    if app.session.sheet_set.as_ref().is_some_and(|s| s.dirty) && sheet_set_rev(app) != expected_rev {
        app.sheetsetdlg.pending_discard = Some((sheet_set_rev(app), req));
        app.sheetsetdlg.notice = Some("Sheet set changed while awaiting confirmation; please confirm again.".into());
        return;
    }
    if save_first {
        exec_sheetset(app, json!({ "action": "save" }), "Saved sheet set.");
        if app.sheetsetdlg.error.is_some() {
            return;
        }
    }
    app.sheetsetdlg.pending_discard = None;
    run_discard(app, req);
}

fn run_discard(app: &mut CadApp, req: PendingDiscard) {
    match req {
        PendingDiscard::OpenCset => handle_post_action(app, PostAction::OpenCset),
        PendingDiscard::OpenCsetPath(path) => exec_sheetset(app, json!({ "action": "open", "path": path }), "Opened sheet set."),
        PendingDiscard::CloseSet => exec_sheetset(app, json!({ "action": "close" }), "Closed sheet set."),
        PendingDiscard::NewSet(name) => exec_sheetset(app, json!({ "action": "new", "name": name }), "Created sheet set."),
    }
}

fn exec_sheetset(app: &mut CadApp, payload: Value, ok_msg: &str) {
    let action = payload.get("action").and_then(Value::as_str).unwrap_or("").to_string();
    match app.run("sheetset", payload) {
        Ok(res) => {
            if matches!(action.as_str(), "new" | "open" | "close" | "save") {
                app.sheetsetdlg.pending_discard = None;
            }
            if matches!(action.as_str(), "new" | "open" | "close") {
                app.sheetsetdlg.selected_subset = None;
                app.sheetsetdlg.selected_sheet = None;
            }
            if action == "syncAttributes" {
                let proc_cnt = res.get("sheetsProcessed").and_then(Value::as_u64).unwrap_or(0);
                let attr_cnt = res.get("attributesUpdated").and_then(Value::as_u64).unwrap_or(0);
                let skipped_len = res.get("skipped").and_then(Value::as_array).map_or(0, Vec::len);
                if skipped_len > 0 {
                    app.sheetsetdlg.error = Some(format!("Skipped {skipped_len} missing or refused sheet(s) during sync."));
                } else {
                    app.sheetsetdlg.error = None;
                }
                app.sheetsetdlg.notice = Some(format!("Processed {proc_cnt} sheet(s), updated {attr_cnt} attribute(s)."));
                return;
            }
            let msg = res.get("message").and_then(Value::as_str).unwrap_or(ok_msg);
            app.sheetsetdlg.notice = Some(msg.to_string());
            app.sheetsetdlg.error = None;
        }
        Err(e) => {
            app.sheetsetdlg.error = Some(e);
            app.sheetsetdlg.notice = None;
        }
    }
}

fn display_name(raw: &str) -> String {
    Path::new(raw).file_name().and_then(|s| s.to_str()).map(str::to_string).unwrap_or_else(|| raw.to_string())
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
        let dir = std::env::temp_dir().join(format!("cadcraft-ssmdlg-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).expect("mkdir");
        TempDir(dir)
    }

    fn test_app() -> CadApp {
        cadcraft_engine::cmd::file::set_io(IoHooks {
            read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
            write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
            plot: None,
        });
        CadApp::new(Session::new(), Services::default())
    }

    #[test]
    fn route_handles_sheetset_and_ssm_and_renders_headless() {
        let dir = test_dir("ssm");
        let d = cadcraft_doc::Drawing::default();
        let bytes = cadcraft_io::write(&d, "plan.dxf").expect("write dxf");
        let dxf_path = dir.join("plan.dxf");
        std::fs::write(&dxf_path, bytes).expect("write file");

        let mut app = test_app();
        assert!(route(&mut app, "sheetset", &json!({ "action": "info" })).is_none());

        assert!(menus::run_ui_command(&mut app, "ssm", &Value::Null).is_some());
        assert_eq!(app.ui.dialog.as_deref(), Some("sheetset"));

        exec_sheetset(&mut app, json!({ "action": "new", "name": "Tower" }), "new");
        exec_sheetset(&mut app, json!({ "action": "addSubset", "name": "Arch" }), "sub");
        let sid = app.session.sheet_set.as_ref().expect("open").data.subsets[0].id.clone();
        exec_sheetset(&mut app, json!({ "action": "addSheet", "drawingPath": dxf_path.to_string_lossy(), "subsetId": sid }), "sh");

        let zip_out = dir.join("tower.zip");
        exec_sheetset(&mut app, json!({ "action": "etransmit", "path": zip_out.to_string_lossy(), "overwrite": true }), "etx");
        assert!(app.sheetsetdlg.error.is_none());
        assert!(zip_out.is_file());

        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut open = true;
        let mut out = ctx.run_ui(Default::default(), |ctx| dialog(&mut app, ctx, &mut open));
        out.textures_delta.clear();
        assert!(open);

        // Switching drawings leaves Sheet Set Manager open!
        app.session.new_drawing(false);
        let mut open_after_switch = true;
        let mut out2 = ctx.run_ui(Default::default(), |ctx| dialog(&mut app, ctx, &mut open_after_switch));
        out2.textures_delta.clear();
        assert!(open_after_switch);

        // Dirty sheet set guards destructive Open / Close / New actions behind `pending_discard`.
        assert!(app.session.sheet_set.as_ref().is_some_and(|s| s.dirty));
        request_destructive(&mut app, PendingDiscard::CloseSet);
        assert!(app.session.sheet_set.is_some(), "dirty set must not close without confirmation");
        assert!(matches!(app.sheetsetdlg.pending_discard, Some((_, PendingDiscard::CloseSet))));
        let rev = sheet_set_rev(&app);
        finish_discard_prompt(&mut app, false, rev, PendingDiscard::CloseSet);
        assert!(app.session.sheet_set.is_none());
        assert_eq!(app.sheetsetdlg.pending_discard, None);
    }
}
