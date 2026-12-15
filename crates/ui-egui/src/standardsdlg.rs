//! Interactive dialogs for CAD Standards (`STANDARDS`, `CHECKSTANDARDS`) and the
//! Layer Translator (`LAYTRANS`).

use std::collections::BTreeMap;
use std::path::Path;

use egui::vec2;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::theme::Tokens;
use crate::{CadApp, Pick};

/// Which of the three CAD Standards dialogs is currently active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Standards,
    Check,
    Laytrans,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditDiff {
    pub field: String,
    pub actual: String,
    pub expected: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditViolation {
    pub id: String,
    pub kind: String,
    pub category: String,
    pub name: String,
    pub fixable: bool,
    #[serde(default)]
    pub differences: Vec<AuditDiff>,
    #[serde(default)]
    pub handles: Vec<String>,
    #[serde(default)]
    pub zoom_handles: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditSummary {
    pub total: usize,
    pub fixable: usize,
    pub non_standard: usize,
    pub overrides: usize,
    pub fixed: usize,
    pub ignored: usize,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckResponse {
    #[serde(default)]
    violations: Vec<AuditViolation>,
    #[serde(default)]
    warnings: Vec<String>,
    #[serde(default)]
    summary: AuditSummary,
}

/// Persistent UI state for `STANDARDS`, `CHECKSTANDARDS`, and `LAYTRANS`.
pub struct State {
    pub uid: Option<u64>,
    pub standards: Vec<String>,
    pub selected_standard: Option<usize>,
    pub check_layers: bool,
    pub check_text_styles: bool,
    pub check_dim_styles: bool,
    pub check_linetypes: bool,
    pub check_non_standard: bool,
    pub check_by_layer: bool,
    pub violations: Vec<AuditViolation>,
    pub ignored_ids: Vec<String>,
    pub summary: Option<AuditSummary>,
    pub selected_violation: Option<usize>,
    pub lt_standards: Vec<String>,
    pub lt_std_layers: Vec<String>,
    pub lt_drawing_layers: Vec<String>,
    pub lt_selected_layer: Option<usize>,
    pub lt_mappings: BTreeMap<String, String>,
    pub lt_force_by_layer: bool,
    pub lt_translate_blocks: bool,
    pub lt_purge: bool,
    pub lt_overwrite: bool,
    pub lt_mapping_file: String,
    pub lt_save_mapping: String,
    pub notice: Option<String>,
    pub error: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            uid: None,
            standards: Vec::new(),
            selected_standard: None,
            check_layers: true,
            check_text_styles: true,
            check_dim_styles: true,
            check_linetypes: true,
            check_non_standard: true,
            check_by_layer: false,
            violations: Vec::new(),
            ignored_ids: Vec::new(),
            summary: None,
            selected_violation: None,
            lt_standards: Vec::new(),
            lt_std_layers: Vec::new(),
            lt_drawing_layers: Vec::new(),
            lt_selected_layer: None,
            lt_mappings: BTreeMap::new(),
            lt_force_by_layer: false,
            lt_translate_blocks: true,
            lt_purge: true,
            lt_overwrite: false,
            lt_mapping_file: String::new(),
            lt_save_mapping: String::new(),
            notice: None,
            error: None,
        }
    }
}

enum PostAction {
    PickAddStandard,
    PickLaytransStandard,
    PickMappingPreset,
    PickSavePreset,
    OpenDialog(DialogKind),
}

/// Route parameterless `STANDARDS`, `CHECKSTANDARDS`, and `LAYTRANS` invocations to their UI dialogs.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if !params.is_null() {
        return None;
    }
    let kind = match id {
        "standards" => DialogKind::Standards,
        "checkstandards" => DialogKind::Check,
        "laytrans" => DialogKind::Laytrans,
        _ => return None,
    };
    open_dialog(app, kind);
    Some(Ok(Value::Null))
}

fn open_dialog(app: &mut CadApp, kind: DialogKind) {
    let uid = app.session.state().ok().map(|s| s.uid);
    app.standardsdlg = State { uid, ..Default::default() };
    sync_from_doc(app, kind);
    app.ui.dialog = Some(dialog_id(kind).to_string());
}

fn dialog_id(kind: DialogKind) -> &'static str {
    match kind {
        DialogKind::Standards => "standards",
        DialogKind::Check => "checkstandards",
        DialogKind::Laytrans => "laytrans",
    }
}

fn sync_from_doc(app: &mut CadApp, kind: DialogKind) {
    if let Ok(val) = app.run("standards", json!({ "action": "list" }))
        && let Some(arr) = val.get("standards").and_then(Value::as_array)
    {
        app.standardsdlg.standards = arr.iter().filter_map(Value::as_str).map(str::to_string).collect();
        if app.standardsdlg.lt_standards.is_empty() {
            app.standardsdlg.lt_standards = app.standardsdlg.standards.clone();
        }
    }
    if let Ok(doc) = app.session.doc() {
        let mut layers: Vec<String> = doc.layers.iter().filter(|l| !l.name.contains('|')).map(|l| l.name.clone()).collect();
        layers.sort_by_key(|a| a.to_ascii_lowercase());
        app.standardsdlg.lt_drawing_layers = layers;
        if app.standardsdlg.lt_selected_layer.is_none() && !app.standardsdlg.lt_drawing_layers.is_empty() {
            app.standardsdlg.lt_selected_layer = Some(0);
        }
    }
    if kind == DialogKind::Laytrans && !app.standardsdlg.lt_standards.is_empty() {
        refresh_standard_layers(app);
    }
    if kind == DialogKind::Check && !app.standardsdlg.standards.is_empty() {
        run_audit(app, false, Vec::new());
    }
}

fn refresh_standard_layers(app: &mut CadApp) {
    let paths = app.standardsdlg.lt_standards.clone();
    match cadcraft_engine::standard_layer_names(&app.session, &paths) {
        Ok(layers) => {
            app.standardsdlg.lt_std_layers = layers;
            app.standardsdlg.error = None;
        }
        Err(e) => {
            app.standardsdlg.error = Some(e.to_string());
        }
    }
}

fn on_its_drawing(app: &CadApp) -> bool {
    app.standardsdlg.uid.is_some() && app.standardsdlg.uid == app.session.state().ok().map(|s| s.uid)
}

/// Render the requested CAD Standards or Layer Translator dialog.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, kind: DialogKind, open: &mut bool) {
    if !on_its_drawing(app) || crate::framework::escape_pressed(ctx) {
        *open = false;
        return;
    }
    let title = match kind {
        DialogKind::Standards => crate::tl!("Configure Standards"),
        DialogKind::Check => crate::tl!("Check Standards"),
        DialogKind::Laytrans => crate::tl!("Layer Translator"),
    };
    let min_w = match kind {
        DialogKind::Standards => 480.0,
        DialogKind::Check | DialogKind::Laytrans => 620.0,
    };
    let mut action: Option<PostAction> = None;
    let mut close_clicked = false;
    egui::Window::new(title).id(egui::Id::unique(dialog_id(kind))).open(open).resizable(true).min_width(min_w).show(ctx, |ui| {
        ui.set_min_width(min_w);
        match kind {
            DialogKind::Standards => show_standards_body(app, ui, &mut close_clicked, &mut action),
            DialogKind::Check => show_check_body(app, ui, &mut close_clicked, &mut action),
            DialogKind::Laytrans => show_laytrans_body(app, ui, &mut close_clicked, &mut action),
        }
    });
    if close_clicked {
        *open = false;
    }
    if let Some(act) = action {
        handle_post_action(app, act);
    }
}

fn run_pick(app: &mut CadApp, pick: Pick, then: impl FnOnce(&mut CadApp, String) -> Result<Value, String> + 'static) {
    if app.pick_then(pick, then).is_none() {
        app.standardsdlg.error = Some("File picker is not available in this environment.".into());
        app.standardsdlg.notice = None;
    }
}

fn try_add_laytrans_standard(app: &mut CadApp, path: String) {
    let mut candidate = app.standardsdlg.lt_standards.clone();
    if !candidate.iter().any(|p| p == &path) {
        candidate.push(path);
    }
    match cadcraft_engine::standard_layer_names(&app.session, &candidate) {
        Ok(layers) => {
            app.standardsdlg.lt_standards = candidate;
            app.standardsdlg.lt_std_layers = layers;
            app.standardsdlg.error = None;
        }
        Err(e) => {
            app.standardsdlg.error = Some(e.to_string());
            app.standardsdlg.notice = None;
        }
    }
}

fn handle_post_action(app: &mut CadApp, act: PostAction) {
    match act {
        PostAction::PickAddStandard => run_pick(app, Pick::Open, |app, path| {
            add_standard_path(app, &path);
            Ok(Value::Null)
        }),
        PostAction::PickLaytransStandard => run_pick(app, Pick::Open, |app, path| {
            try_add_laytrans_standard(app, path);
            Ok(Value::Null)
        }),
        PostAction::PickMappingPreset => run_pick(app, Pick::Open, |app, path| {
            app.standardsdlg.lt_mapping_file = path;
            Ok(Value::Null)
        }),
        PostAction::PickSavePreset => run_pick(app, Pick::Save("layer-mapping.json".into()), |app, path| {
            app.standardsdlg.lt_save_mapping = path;
            Ok(Value::Null)
        }),
        PostAction::OpenDialog(kind) => open_dialog(app, kind),
    }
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

fn display_filename(path: &str) -> String {
    Path::new(path).file_name().and_then(|s| s.to_str()).map(str::to_string).unwrap_or_else(|| path.to_string())
}

fn show_standards_body(app: &mut CadApp, ui: &mut egui::Ui, close_clicked: &mut bool, action: &mut Option<PostAction>) {
    let t = Tokens::get();
    ui.label(crate::tl!("Associated standards drawings (.dws/.dwt/.dwg/.dxf) checked in priority order:"));
    ui.add_space(6.0);

    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_min_width(440.0);
        ui.set_min_height(150.0);
        if app.standardsdlg.standards.is_empty() {
            ui.colored_label(t.text_dim, crate::tl!("No standards files attached."));
        } else {
            egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                for (i, path) in app.standardsdlg.standards.iter().enumerate() {
                    let selected = app.standardsdlg.selected_standard == Some(i);
                    let label = format!("{}. {}  ({})", i + 1, display_filename(path), path);
                    if ui.selectable_label(selected, label).clicked() {
                        app.standardsdlg.selected_standard = Some(i);
                    }
                }
            });
        }
    });

    ui.add_space(6.0);
    let mut move_delta: Option<(usize, isize)> = None;
    let mut remove_idx: Option<usize> = None;
    let mut clear_all = false;
    ui.horizontal(|ui| {
        if ui.button(crate::tl!("Add...")).clicked() {
            *action = Some(PostAction::PickAddStandard);
        }
        let sel = app.standardsdlg.selected_standard;
        let count = app.standardsdlg.standards.len();
        if ui.add_enabled(sel.is_some_and(|i| i > 0), egui::Button::new(crate::tl!("Move Up"))).clicked()
            && let Some(i) = sel
        {
            move_delta = Some((i, -1));
        }
        if ui.add_enabled(sel.is_some_and(|i| i + 1 < count), egui::Button::new(crate::tl!("Move Down"))).clicked()
            && let Some(i) = sel
        {
            move_delta = Some((i, 1));
        }
        if ui.add_enabled(sel.is_some(), egui::Button::new(crate::tl!("Remove"))).clicked()
            && let Some(i) = sel
        {
            remove_idx = Some(i);
        }
        if ui.add_enabled(count > 0, egui::Button::new(crate::tl!("Clear All"))).clicked() {
            clear_all = true;
        }
    });

    if let Some((i, d)) = move_delta {
        let j = (i as isize + d) as usize;
        let mut next = app.standardsdlg.standards.clone();
        next.swap(i, j);
        apply_standards_list(app, next, Some(j));
    } else if let Some(i) = remove_idx {
        let mut next = app.standardsdlg.standards.clone();
        next.remove(i);
        let next_sel = (!next.is_empty()).then(|| i.min(next.len() - 1));
        apply_standards_list(app, next, next_sel);
    } else if clear_all {
        apply_standards_list(app, Vec::new(), None);
    }

    show_feedback(ui, app.standardsdlg.error.as_deref(), app.standardsdlg.notice.as_deref());
    ui.separator();
    ui.horizontal(|ui| {
        if ui.add_enabled(!app.standardsdlg.standards.is_empty(), egui::Button::new(crate::tl!("Check Standards..."))).clicked() {
            *action = Some(PostAction::OpenDialog(DialogKind::Check));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_sized(vec2(88.0, 26.0), egui::Button::new(crate::tl!("Close"))).clicked() {
                *close_clicked = true;
            }
        });
    });
}

fn add_standard_path(app: &mut CadApp, path: &str) {
    match app.run("standards", json!({ "action": "add", "path": path })) {
        Ok(val) => {
            if let Some(arr) = val.get("standards").and_then(Value::as_array) {
                app.standardsdlg.standards = arr.iter().filter_map(Value::as_str).map(str::to_string).collect();
                app.standardsdlg.selected_standard = app.standardsdlg.standards.len().checked_sub(1);
            }
            app.standardsdlg.error = None;
            app.standardsdlg.notice = Some(format!("Attached {}", display_filename(path)));
        }
        Err(e) => {
            app.standardsdlg.error = Some(e);
            app.standardsdlg.notice = None;
        }
    }
}

fn apply_standards_list(app: &mut CadApp, next: Vec<String>, next_sel: Option<usize>) {
    match app.run("standards", json!({ "action": "set", "paths": next })) {
        Ok(val) => {
            if let Some(arr) = val.get("standards").and_then(Value::as_array) {
                app.standardsdlg.standards = arr.iter().filter_map(Value::as_str).map(str::to_string).collect();
            }
            app.standardsdlg.selected_standard = next_sel;
            app.standardsdlg.error = None;
        }
        Err(e) => {
            app.standardsdlg.error = Some(e);
            app.standardsdlg.notice = None;
        }
    }
}

fn show_check_body(app: &mut CadApp, ui: &mut egui::Ui, close_clicked: &mut bool, action: &mut Option<PostAction>) {
    let t = Tokens::get();
    ui.horizontal_wrapped(|ui| {
        ui.label(crate::tl!("Categories:"));
        ui.checkbox(&mut app.standardsdlg.check_layers, crate::tl!("Layers"));
        ui.checkbox(&mut app.standardsdlg.check_text_styles, crate::tl!("Text Styles"));
        ui.checkbox(&mut app.standardsdlg.check_dim_styles, crate::tl!("Dim Styles"));
        ui.checkbox(&mut app.standardsdlg.check_linetypes, crate::tl!("Linetypes"));
    });
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut app.standardsdlg.check_non_standard, crate::tl!("Flag non-standard names"));
        ui.checkbox(&mut app.standardsdlg.check_by_layer, crate::tl!("Flag entity ByLayer overrides"));
    });
    ui.horizontal(|ui| {
        if ui.button(crate::tl!("Run Audit")).clicked() {
            run_audit(app, false, Vec::new());
        }
        let has_fixable = app.standardsdlg.violations.iter().any(|v| v.fixable);
        if ui.add_enabled(has_fixable, egui::Button::new(crate::tl!("Fix All Fixable"))).clicked() {
            run_audit(app, true, Vec::new());
        }
        if ui.button(crate::tl!("Configure Standards...")).clicked() {
            *action = Some(PostAction::OpenDialog(DialogKind::Standards));
        }
    });

    if let Some(sum) = &app.standardsdlg.summary {
        ui.colored_label(
            t.text_dim,
            format!(
                "Total: {} | Fixable: {} | Non-standard: {} | Overrides: {} | Fixed: {} | Ignored: {}",
                sum.total, sum.fixable, sum.non_standard, sum.overrides, sum.fixed, sum.ignored
            ),
        );
    }

    ui.add_space(4.0);
    let mut fix_id: Option<String> = None;
    let mut ignore_id: Option<String> = None;
    let mut zoom_handles: Option<Vec<String>> = None;

    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_min_width(580.0);
        ui.set_min_height(180.0);
        if app.standardsdlg.violations.is_empty() {
            let msg = if app.standardsdlg.standards.is_empty() {
                crate::tl!("Attach one or more standards files, then click Run Audit.")
            } else {
                crate::tl!("No standards violations reported.")
            };
            ui.colored_label(t.text_dim, msg);
        } else {
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for (i, v) in app.standardsdlg.violations.iter().enumerate() {
                    let selected = app.standardsdlg.selected_violation == Some(i);
                    let row = format!("[{}] {} — {}", v.category, v.name, v.kind);
                    if ui.selectable_label(selected, row).clicked() {
                        app.standardsdlg.selected_violation = Some(i);
                    }
                    if selected {
                        show_violation_details(ui, v, &mut fix_id, &mut ignore_id, &mut zoom_handles);
                    }
                }
            });
        }
    });

    if let Some(id) = fix_id {
        run_audit(app, false, vec![id]);
    } else if let Some(id) = ignore_id {
        if !app.standardsdlg.ignored_ids.iter().any(|x| x == &id) {
            app.standardsdlg.ignored_ids.push(id);
        }
        run_audit(app, false, Vec::new());
    } else if let Some(handles) = zoom_handles {
        zoom_to_handles(app, handles);
    }

    show_feedback(ui, app.standardsdlg.error.as_deref(), app.standardsdlg.notice.as_deref());
    ui.separator();
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_sized(vec2(88.0, 26.0), egui::Button::new(crate::tl!("Close"))).clicked() {
                *close_clicked = true;
            }
        });
    });
}

fn show_violation_details(
    ui: &mut egui::Ui,
    v: &AuditViolation,
    fix_id: &mut Option<String>,
    ignore_id: &mut Option<String>,
    zoom_handles: &mut Option<Vec<String>>,
) {
    let t = Tokens::get();
    ui.indent(&v.id, |ui| {
        for diff in &v.differences {
            ui.colored_label(t.text_dim, format!("{}: {} -> expected {}", diff.field, diff.actual, diff.expected));
        }
        if !v.handles.is_empty() {
            let suffix = if v.zoom_handles.is_empty() { " (not placed)" } else { "" };
            ui.colored_label(t.text_dim, format!("Affected entities: {}{suffix}", v.handles.len()));
        }
        ui.horizontal(|ui| {
            if v.fixable && ui.small_button(crate::tl!("Fix")).clicked() {
                *fix_id = Some(v.id.clone());
            }
            if ui.small_button(crate::tl!("Ignore")).clicked() {
                *ignore_id = Some(v.id.clone());
            }
            if !v.handles.is_empty()
                && ui.add_enabled(!v.zoom_handles.is_empty(), egui::Button::new(crate::tl!("Zoom to Offender")).small()).clicked()
            {
                *zoom_handles = Some(v.zoom_handles.clone());
            }
        });
    });
}

fn zoom_to_handles(app: &mut CadApp, handles: Vec<String>) {
    match app.run("zoom.object", json!({ "handles": handles })) {
        Ok(res) => {
            if let Some(refused) = res.get("refused").and_then(Value::as_str) {
                app.standardsdlg.notice = Some(refused.to_string());
            } else {
                app.standardsdlg.notice = Some("Zoomed view to offender.".into());
            }
            app.standardsdlg.error = None;
        }
        Err(e) => app.standardsdlg.error = Some(e),
    }
}

fn run_audit(app: &mut CadApp, fix: bool, fix_ids: Vec<String>) {
    let mut cats = Vec::new();
    if app.standardsdlg.check_layers {
        cats.push("layers");
    }
    if app.standardsdlg.check_text_styles {
        cats.push("textStyles");
    }
    if app.standardsdlg.check_dim_styles {
        cats.push("dimStyles");
    }
    if app.standardsdlg.check_linetypes {
        cats.push("linetypes");
    }
    let payload = json!({
        "categories": cats,
        "checkNonStandard": app.standardsdlg.check_non_standard,
        "checkByLayer": app.standardsdlg.check_by_layer,
        "fix": fix,
        "fixIds": fix_ids,
        "ignoreIds": app.standardsdlg.ignored_ids,
    });
    match app.run("checkstandards", payload) {
        Ok(val) => match serde_json::from_value::<CheckResponse>(val) {
            Ok(parsed) => {
                app.standardsdlg.notice = (parsed.summary.fixed > 0).then(|| format!("Fixed {} violation(s).", parsed.summary.fixed));
                app.standardsdlg.error = (!parsed.warnings.is_empty()).then(|| parsed.warnings.join(" "));
                app.standardsdlg.violations = parsed.violations;
                app.standardsdlg.summary = Some(parsed.summary);
                app.standardsdlg.selected_violation = (!app.standardsdlg.violations.is_empty()).then_some(0);
            }
            Err(e) => app.standardsdlg.error = Some(e.to_string()),
        },
        Err(e) => app.standardsdlg.error = Some(e),
    }
}

fn show_laytrans_body(app: &mut CadApp, ui: &mut egui::Ui, close_clicked: &mut bool, action: &mut Option<PostAction>) {
    let t = Tokens::get();
    ui.horizontal(|ui| {
        ui.label(crate::tl!("Target standards:"));
        if ui.button(crate::tl!("Load Standard...")).clicked() {
            *action = Some(PostAction::PickLaytransStandard);
        }
        if ui.add_enabled(!app.standardsdlg.lt_standards.is_empty(), egui::Button::new(crate::tl!("Clear Standards"))).clicked() {
            app.standardsdlg.lt_standards.clear();
            app.standardsdlg.lt_std_layers.clear();
        }
        if ui.add_enabled(!app.standardsdlg.lt_std_layers.is_empty(), egui::Button::new(crate::tl!("Map Same Names"))).clicked() {
            map_same_names(&mut app.standardsdlg);
        }
        if ui.button(crate::tl!("Clear Mappings")).clicked() {
            app.standardsdlg.lt_mappings.clear();
        }
    });
    if app.standardsdlg.lt_standards.is_empty() {
        ui.colored_label(t.text_dim, crate::tl!("No target standards loaded; choose a .dws/.dwg/.dxf/.dwt file or use a mapping preset."));
    } else {
        let names: Vec<String> = app.standardsdlg.lt_standards.iter().map(|p| display_filename(p)).collect();
        ui.colored_label(t.text_dim, format!("Loaded: {} ({} target layers)", names.join(", "), app.standardsdlg.lt_std_layers.len()));
    }

    ui.add_space(4.0);
    show_layer_mapping_grid(ui, &mut app.standardsdlg);

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(crate::tl!("Mapping preset:"));
        ui.add(egui::TextEdit::singleline(&mut app.standardsdlg.lt_mapping_file).desired_width(240.0));
        if ui.button(crate::tl!("Browse...")).clicked() {
            *action = Some(PostAction::PickMappingPreset);
        }
    });
    ui.horizontal(|ui| {
        ui.label(crate::tl!("Save preset to:"));
        ui.add(egui::TextEdit::singleline(&mut app.standardsdlg.lt_save_mapping).desired_width(240.0));
        if ui.button(crate::tl!("Save As...")).clicked() {
            *action = Some(PostAction::PickSavePreset);
        }
    });

    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut app.standardsdlg.lt_force_by_layer, crate::tl!("Force ByLayer"));
        ui.checkbox(&mut app.standardsdlg.lt_translate_blocks, crate::tl!("Translate Blocks"));
        ui.checkbox(&mut app.standardsdlg.lt_purge, crate::tl!("Purge Source Layers"));
        ui.checkbox(&mut app.standardsdlg.lt_overwrite, crate::tl!("Overwrite Existing Preset"));
    });

    show_feedback(ui, app.standardsdlg.error.as_deref(), app.standardsdlg.notice.as_deref());
    ui.separator();
    let can_translate = !app.standardsdlg.lt_mappings.is_empty() || !app.standardsdlg.lt_mapping_file.trim().is_empty();
    let mut do_translate = false;
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_sized(vec2(96.0, 26.0), egui::Button::new(crate::tl!("Translate"))).clicked() && can_translate {
                do_translate = true;
            }
            if ui.add_sized(vec2(88.0, 26.0), egui::Button::new(crate::tl!("Close"))).clicked() {
                *close_clicked = true;
            }
        });
    });
    if do_translate {
        run_laytrans_from_state(app);
    }
}

fn show_layer_mapping_grid(ui: &mut egui::Ui, st: &mut State) {
    let std_layers = st.lt_std_layers.clone();
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_min_width(580.0);
        egui::ScrollArea::vertical().max_height(190.0).show(ui, |ui| {
            egui::Grid::new("laytrans_map_grid").num_columns(3).striped(true).show(ui, |ui| {
                ui.strong(crate::tl!("Drawing Layer"));
                ui.strong(crate::tl!("Target Layer"));
                ui.strong(crate::tl!("Standard Choice"));
                ui.end_row();
                for dl in &st.lt_drawing_layers {
                    ui.label(dl.as_str());
                    let mut target = st.lt_mappings.get(dl).cloned().unwrap_or_default();
                    let edit = ui.add(egui::TextEdit::singleline(&mut target).desired_width(170.0));
                    if edit.changed() {
                        set_mapping_entry(&mut st.lt_mappings, dl, target.clone());
                    }
                    let mut picked = st.lt_mappings.get(dl).cloned().unwrap_or_else(|| "(unmapped)".into());
                    egui::ComboBox::from_id_salt(("lt_combo", dl.as_str())).selected_text(picked.as_str()).width(170.0).show_ui(ui, |ui| {
                        if ui.selectable_label(target.is_empty(), "(unmapped)").clicked() {
                            st.lt_mappings.remove(dl);
                        }
                        for sl in &std_layers {
                            if ui.selectable_value(&mut picked, sl.clone(), sl.as_str()).clicked() {
                                st.lt_mappings.insert(dl.clone(), sl.clone());
                            }
                        }
                    });
                    ui.end_row();
                }
            });
        });
    });
}

fn set_mapping_entry(map: &mut BTreeMap<String, String>, from: &str, to: String) {
    if to.trim().is_empty() {
        map.remove(from);
    } else {
        map.insert(from.to_string(), to);
    }
}

fn map_same_names(st: &mut State) {
    let by_lower: BTreeMap<String, String> = st.lt_std_layers.iter().map(|s| (s.to_ascii_lowercase(), s.clone())).collect();
    for dl in &st.lt_drawing_layers {
        if let Some(target) = by_lower.get(&dl.to_ascii_lowercase()) {
            st.lt_mappings.insert(dl.clone(), target.clone());
        }
    }
}

fn run_laytrans_from_state(app: &mut CadApp) {
    let st = &app.standardsdlg;
    let map: serde_json::Map<String, Value> = st
        .lt_mappings
        .iter()
        .filter(|(_, to)| !to.trim().is_empty())
        .map(|(from, to)| (from.clone(), Value::String(to.trim().to_string())))
        .collect();
    let payload = json!({
        "map": map,
        "standards": st.lt_standards,
        "mapSameNames": false,
        "mappingFile": (!st.lt_mapping_file.trim().is_empty()).then(|| st.lt_mapping_file.trim()),
        "saveMapping": (!st.lt_save_mapping.trim().is_empty()).then(|| st.lt_save_mapping.trim()),
        "forceByLayer": st.lt_force_by_layer,
        "translateBlocks": st.lt_translate_blocks,
        "purge": st.lt_purge,
        "overwrite": st.lt_overwrite,
    });
    match app.run("laytrans", payload) {
        Ok(res) => {
            let moved = res.get("objectsMoved").and_then(Value::as_u64).unwrap_or(0);
            let purged = res.get("layersPurged").and_then(Value::as_u64).unwrap_or(0);
            app.standardsdlg.notice = Some(format!("Translated layers: {moved} object(s) moved, {purged} layer(s) purged."));
            app.standardsdlg.error = None;
            sync_from_doc(app, DialogKind::Laytrans);
        }
        Err(e) => app.standardsdlg.error = Some(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Services, menus};
    use cadcraft_doc::Layer;
    use cadcraft_engine::{Session, cmd::file::IoHooks};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn test_dir(tag: &str) -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("cadcraft-standardsdlg-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn install_test_io() {
        cadcraft_engine::cmd::file::set_io(IoHooks {
            read: |bytes, name| cadcraft_io::read(bytes, name).map_err(|e| e.to_string()),
            write: |doc, name| cadcraft_io::write(doc, name).map_err(|e| e.to_string()),
            plot: None,
        });
    }

    fn test_app() -> CadApp {
        install_test_io();
        let mut s = Session::new();
        let _ = s.new_drawing(false);
        CadApp::new(s, Services::default())
    }

    fn write_std_file(dir: &Path, name: &str, std_doc: &cadcraft_doc::Drawing) -> String {
        install_test_io();
        let path = dir.join(name);
        let bytes = cadcraft_io::write(std_doc, name).expect("write standards drawing");
        std::fs::write(&path, bytes).expect("write std file");
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn route_opens_each_dialog_only_when_params_null() {
        let mut app = test_app();
        assert!(route(&mut app, "standards", &json!({"action": "list"})).is_none());

        assert!(route(&mut app, "standards", &Value::Null).is_some());
        assert_eq!(app.ui.dialog.as_deref(), Some("standards"));

        assert!(route(&mut app, "checkstandards", &Value::Null).is_some());
        assert_eq!(app.ui.dialog.as_deref(), Some("checkstandards"));

        assert!(route(&mut app, "laytrans", &Value::Null).is_some());
        assert_eq!(app.ui.dialog.as_deref(), Some("laytrans"));
    }

    #[test]
    fn checkstandards_fixes_and_zooms_via_dialog_helpers() {
        let dir = test_dir("check");
        let mut std_doc = cadcraft_doc::Drawing::default();
        std_doc.layers.push(Layer { name: "A-WALL".into(), color: cadcraft_color::Color::from_aci(1), ..Default::default() });
        let std_path = write_std_file(&dir, "office.dxf", &std_doc);

        let mut app = test_app();
        {
            let doc = app.session.doc_mut().expect("doc");
            doc.layers.push(Layer { name: "A-WALL".into(), color: cadcraft_color::Color::from_aci(5), ..Default::default() });
            doc.layers.push(Layer { name: "NONSTD".into(), color: cadcraft_color::Color::from_aci(7), ..Default::default() });
        }
        app.session.execute("layer.current", &json!({ "name": "NONSTD" })).expect("set clayer");
        app.session.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).expect("draw line");

        open_dialog(&mut app, DialogKind::Standards);
        add_standard_path(&mut app, &std_path);
        assert_eq!(app.standardsdlg.standards.len(), 1);

        open_dialog(&mut app, DialogKind::Check);
        assert!(app.standardsdlg.violations.iter().any(|v| v.category == "layers" && v.name == "A-WALL" && v.fixable));
        let offender = app.standardsdlg.violations.iter().find(|v| v.name == "NONSTD").expect("non-standard violation").zoom_handles.clone();
        assert_eq!(offender.len(), 1);
        zoom_to_handles(&mut app, offender);
        assert!(app.standardsdlg.error.is_none());

        run_audit(&mut app, true, Vec::new());
        assert_eq!(app.session.doc().expect("doc").layer("A-WALL").expect("A-WALL").color, cadcraft_color::Color::from_aci(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn laytrans_loads_standard_layers_maps_same_and_renders_headless() {
        let dir = test_dir("laytrans");
        let mut std_doc = cadcraft_doc::Drawing::default();
        std_doc.layers.push(Layer { name: "A-WALL".into(), color: cadcraft_color::Color::from_aci(3), ..Default::default() });
        let std_path = write_std_file(&dir, "layers.dxf", &std_doc);

        let mut app = test_app();
        {
            let doc = app.session.doc_mut().expect("doc");
            doc.layers.push(Layer { name: "a-wall".into(), color: cadcraft_color::Color::from_aci(7), ..Default::default() });
        }
        app.session.execute("layer.current", &json!({ "name": "a-wall" })).expect("set clayer");
        app.session.execute("line", &json!({ "points": [[0, 0], [5, 0]] })).expect("draw line");

        let _ = menus::run_ui_command(&mut app, "laytrans", &Value::Null);
        app.standardsdlg.lt_standards = vec![std_path];
        refresh_standard_layers(&mut app);
        assert!(app.standardsdlg.lt_std_layers.iter().any(|l| l == "A-WALL"));
        map_same_names(&mut app.standardsdlg);
        assert_eq!(app.standardsdlg.lt_mappings.get("a-wall").map(String::as_str), Some("A-WALL"));
        app.standardsdlg.lt_overwrite = true;
        run_laytrans_from_state(&mut app);
        assert!(app.standardsdlg.error.is_none());

        // Missing standard file does not pollute lt_standards, and unavailable picker reports error.
        try_add_laytrans_standard(&mut app, dir.join("missing.dws").to_string_lossy().into_owned());
        assert_eq!(app.standardsdlg.lt_standards.len(), 1);
        assert!(app.standardsdlg.error.is_some());
        handle_post_action(&mut app, PostAction::PickAddStandard);
        assert!(app.standardsdlg.error.as_deref().is_some_and(|e| e.contains("picker")));

        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        for kind in [DialogKind::Standards, DialogKind::Check, DialogKind::Laytrans] {
            let mut open = true;
            let mut out = ctx.run_ui(Default::default(), |ctx| dialog(&mut app, ctx, kind, &mut open));
            out.textures_delta.clear();
            assert!(open);
        }

        // Switching drawings closes the dialog safely.
        app.session.new_drawing(false);
        let mut open = true;
        let mut out = ctx.run_ui(Default::default(), |ctx| dialog(&mut app, ctx, DialogKind::Standards, &mut open));
        out.textures_delta.clear();
        assert!(!open);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_response_separates_zoom_handles_and_surfaces_warnings() {
        let dir = test_dir("zoom-warnings");
        let mut std_doc = cadcraft_doc::Drawing::default();
        std_doc.dim_styles.push(cadcraft_doc::DimStyle { name: "CUSTOM_DIM".into(), arrow_block: "HEAD".into(), scale: 2.0, ..Default::default() });
        let std_path = write_std_file(&dir, "custom.dxf", &std_doc);

        let mut app = test_app();
        let (placed_def_hex, placed_ins_hex, unplaced_def_hex) = {
            let doc = app.session.doc_mut().expect("doc");
            doc.layers.push(Layer { name: "BAD_PLACED".into(), ..Default::default() });
            doc.layers.push(Layer { name: "BAD_UNPLACED".into(), ..Default::default() });
            doc.dim_styles.push(cadcraft_doc::DimStyle { name: "CUSTOM_DIM".into(), arrow_block: "HEAD".into(), scale: 1.0, ..Default::default() });
            doc.blocks.insert("*D1".into(), std::sync::Arc::new(cadcraft_doc::Block::new("*D1")));
            let dm_h = doc.new_handle();
            let dm = cadcraft_doc::Dimension {
                kind: cadcraft_doc::DimKind::Linear { rotation: 0.0 },
                defpt: cadcraft_doc::geom::Vec3::new(10.0, 5.0, 0.0),
                text_mid: cadcraft_doc::geom::Vec3::new(5.0, 5.0, 0.0),
                p13: cadcraft_doc::geom::Vec3::ZERO,
                p14: cadcraft_doc::geom::Vec3::new(10.0, 0.0, 0.0),
                p15: cadcraft_doc::geom::Vec3::ZERO,
                p16: cadcraft_doc::geom::Vec3::ZERO,
                text: String::new(),
                style: "CUSTOM_DIM".into(),
                measurement: 10.0,
                text_rotation: 0.0,
                user_text_pos: false,
                block: Some("*D1".into()),
                insertion_point: cadcraft_doc::geom::Vec3::ZERO,
                overrides: Default::default(),
                assoc: Vec::new(),
                marks: cadcraft_doc::DimMarks::default(),
            };
            doc.model.push(cadcraft_doc::Entity::new(dm_h, cadcraft_doc::EntityKind::Dimension(dm)));

            let mut pblk = cadcraft_doc::Block::new("PLACED_BLK");
            let pd_h = doc.new_handle();
            let mut pl = cadcraft_doc::Entity::new(
                pd_h,
                cadcraft_doc::EntityKind::Line(cadcraft_doc::Line {
                    a: cadcraft_doc::geom::Vec3::ZERO,
                    b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0),
                }),
            );
            pl.common.layer = "BAD_PLACED".into();
            pblk.entities.push(pl);
            doc.blocks.insert("PLACED_BLK".into(), std::sync::Arc::new(pblk));

            let mut ublk = cadcraft_doc::Block::new("UNPLACED_BLK");
            let ud_h = doc.new_handle();
            let mut ul = cadcraft_doc::Entity::new(
                ud_h,
                cadcraft_doc::EntityKind::Line(cadcraft_doc::Line {
                    a: cadcraft_doc::geom::Vec3::ZERO,
                    b: cadcraft_doc::geom::Vec3::new(2.0, 0.0, 0.0),
                }),
            );
            ul.common.layer = "BAD_UNPLACED".into();
            ublk.entities.push(ul);
            doc.blocks.insert("UNPLACED_BLK".into(), std::sync::Arc::new(ublk));

            let ins_h = doc.new_handle();
            let mut ins = cadcraft_doc::Entity::new(
                ins_h,
                cadcraft_doc::EntityKind::Insert(cadcraft_doc::Insert { block: "PLACED_BLK".into(), ..Default::default() }),
            );
            ins.common.layer = "0".into();
            doc.model.push(ins);
            (pd_h.hex(), ins_h.hex(), ud_h.hex())
        };

        open_dialog(&mut app, DialogKind::Standards);
        add_standard_path(&mut app, &std_path);
        open_dialog(&mut app, DialogKind::Check);

        let placed = app.standardsdlg.violations.iter().find(|v| v.name == "BAD_PLACED").expect("placed layer violation");
        assert_eq!(placed.handles, vec![placed_def_hex]);
        assert_eq!(placed.zoom_handles, vec![placed_ins_hex]);

        let unplaced = app.standardsdlg.violations.iter().find(|v| v.name == "BAD_UNPLACED").expect("unplaced layer violation");
        assert_eq!(unplaced.handles, vec![unplaced_def_hex]);
        assert!(unplaced.zoom_handles.is_empty());

        run_audit(&mut app, true, Vec::new());
        assert!(app.standardsdlg.error.as_deref().is_some_and(|e| e.contains("HEAD")), "warnings must surface in error banner");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
