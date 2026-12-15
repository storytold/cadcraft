//! Interactive 4-step Data Extraction Wizard (`DATAEXTRACTION` / `EATTEXT` / `DX`).
//!
//! Typed commands with no JSON parameters (and menu invocations) open this wizard. Programmatic
//! JSON calls pass directly through to the engine command so scripts, LISP, and MCP stay headless.

#[cfg(not(target_arch = "wasm32"))]
use std::io::Read;

use cadcraft_doc::{DataExtractionSpec, ExtractionAggregate, ExtractionFilter, ExtractionSort};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::CadApp;
use crate::theme::Tokens;

/// Most bytes read when importing a `.dxe` extraction template in the wizard.
#[cfg(not(target_arch = "wasm32"))]
const MAX_DXE_BYTES: u64 = 1 << 20;

/// Active wizard page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WizardStep {
    #[default]
    Source,
    Query,
    Preview,
    Output,
}

impl WizardStep {
    fn label(self) -> &'static str {
        match self {
            Self::Source => "1. Source",
            Self::Query => "2. Query",
            Self::Preview => "3. Preview",
            Self::Output => "4. Output",
        }
    }
}

/// Entity scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    EntireDrawing,
    Selection,
}

/// Extraction target mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExtractMode {
    #[default]
    Blocks,
    Entities,
}

/// Editable filter row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterRow {
    pub property: String,
    pub op: String,
    pub value: String,
}

impl Default for FilterRow {
    fn default() -> Self {
        Self { property: "Layer".into(), op: "=".into(), value: String::new() }
    }
}

/// Editable aggregate row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AggRow {
    pub column: String,
    pub op: String,
    pub alias: String,
}

impl Default for AggRow {
    fn default() -> Self {
        Self { column: "Length".into(), op: "sum".into(), alias: String::new() }
    }
}

#[derive(Deserialize)]
struct DxeFile {
    version: u32,
    spec: DataExtractionSpec,
}

/// Wizard dialog state while `DATAEXTRACTION` is open.
pub struct State {
    pub step: WizardStep,
    pub mode: ExtractMode,
    pub scope: Scope,
    pub selected_handles: Vec<String>,
    pub blocks: String,
    pub tags: String,
    pub types: String,
    pub layers: String,
    pub nested: bool,
    pub properties: String,
    pub combine: bool,
    pub totals_row: bool,
    pub filters: Vec<FilterRow>,
    pub group_by: String,
    pub aggregates: Vec<AggRow>,
    pub sort_column: String,
    pub sort_desc: bool,
    pub extra_sort: Vec<ExtractionSort>,
    pub preview_columns: Vec<String>,
    pub preview_rows: Vec<Vec<String>>,
    pub preview_total_rows: usize,
    pub insert_table: bool,
    pub table_title: String,
    pub at_x: String,
    pub at_y: String,
    pub live_link: bool,
    pub export_file: bool,
    pub file_path: String,
    pub sheet_name: String,
    pub save_template: bool,
    pub template_save_path: String,
    pub template_load_path: String,
    pub error: Option<String>,
    pub status: Option<String>,
    uid: Option<u64>,
    instance_id: u64,
    imported_properties: Option<(String, Vec<String>)>,
    imported_group_by: Option<(String, Vec<String>)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            step: WizardStep::Source,
            mode: ExtractMode::Blocks,
            scope: Scope::EntireDrawing,
            selected_handles: Vec::new(),
            blocks: "*".into(),
            tags: "*".into(),
            types: "Line,Polyline,Circle,Hatch".into(),
            layers: "*".into(),
            nested: false,
            properties: String::new(),
            combine: true,
            totals_row: false,
            filters: Vec::new(),
            group_by: String::new(),
            aggregates: Vec::new(),
            sort_column: String::new(),
            sort_desc: false,
            extra_sort: Vec::new(),
            preview_columns: Vec::new(),
            preview_rows: Vec::new(),
            preview_total_rows: 0,
            insert_table: true,
            table_title: String::new(),
            at_x: "0".into(),
            at_y: "0".into(),
            live_link: true,
            export_file: false,
            file_path: String::new(),
            sheet_name: "Extraction".into(),
            save_template: false,
            template_save_path: String::new(),
            template_load_path: String::new(),
            error: None,
            status: None,
            uid: None,
            instance_id: 0,
            imported_properties: None,
            imported_group_by: None,
        }
    }
}

impl State {
    pub fn reset(&mut self) {
        let next_id = self.instance_id.wrapping_add(1).max(1);
        *self = Self::default();
        self.instance_id = next_id;
    }

    fn set_mode(&mut self, mode: ExtractMode) {
        if self.mode != mode && mode == ExtractMode::Entities {
            // Switching manually away from Blocks clears hidden block/tag filters so they don't silently narrow entity queries.
            self.blocks = "*".into();
            self.tags = "*".into();
        }
        self.mode = mode;
    }

    /// Populate wizard fields from a parsed `.dxe` [`DataExtractionSpec`].
    pub fn apply_spec(&mut self, spec: &DataExtractionSpec) {
        let entity_mode = spec.types.is_some()
            || spec.layers.is_some()
            || !spec.properties.is_empty()
            || !spec.filters.is_empty()
            || !spec.group_by.is_empty()
            || !spec.aggregates.is_empty();
        self.mode = if entity_mode { ExtractMode::Entities } else { ExtractMode::Blocks };
        self.blocks = spec.blocks.clone().unwrap_or_else(|| "*".into());
        self.tags = spec.tags.clone().unwrap_or_else(|| "*".into());
        self.types = spec.types.clone().unwrap_or_else(|| "*".into());
        self.layers = spec.layers.clone().unwrap_or_else(|| "*".into());
        self.nested = spec.nested;
        self.combine = spec.combine.unwrap_or(true);
        self.totals_row = spec.totals_row;
        let props_joined = spec.properties.join(", ");
        self.properties = props_joined.clone();
        self.imported_properties = (!spec.properties.is_empty()).then(|| (props_joined, spec.properties.clone()));
        self.filters = spec.filters.iter().map(|f| FilterRow { property: f.property.clone(), op: f.op.clone(), value: f.value.clone() }).collect();
        let group_joined = spec.group_by.join(", ");
        self.group_by = group_joined.clone();
        self.imported_group_by = (!spec.group_by.is_empty()).then(|| (group_joined, spec.group_by.clone()));
        self.aggregates = spec
            .aggregates
            .iter()
            .map(|a| AggRow { column: a.column.clone(), op: a.op.clone(), alias: a.alias.clone().unwrap_or_default() })
            .collect();
        if let Some(first_sort) = spec.sort_by.first() {
            self.sort_column = first_sort.column.clone();
            self.sort_desc = first_sort.desc;
            self.extra_sort = spec.sort_by.iter().skip(1).cloned().collect();
        } else {
            self.sort_column.clear();
            self.sort_desc = false;
            self.extra_sort.clear();
        }
        self.table_title = spec.title.clone().unwrap_or_default();
    }
}

/// Intercept interactive `DATAEXTRACTION` / `EATTEXT` / `DX` invocations with no JSON params.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if !matches!(id, "dataextraction" | "eattext" | "dx") || !params.is_null() {
        return None;
    }
    app.extract_dlg.reset();
    app.extract_dlg.uid = app.session.state().ok().map(|s| s.uid);
    if let Ok(st) = app.session.state() {
        let sel = st.shown_selection();
        if !sel.is_empty() {
            app.extract_dlg.scope = Scope::Selection;
            app.extract_dlg.selected_handles = sel.iter().map(|h| h.hex()).collect();
        }
    }
    app.ui.dialog = Some("dataextraction".into());
    Some(Ok(Value::Null))
}

fn on_its_drawing(app: &CadApp) -> bool {
    app.extract_dlg.uid.is_some() && app.session.state().ok().map(|s| s.uid) == app.extract_dlg.uid
}

enum Action {
    None,
    BrowseTemplateLoad,
    LoadTemplate,
    RefreshPreview,
    BrowseFileSave,
    BrowseTemplateSave,
}

fn split_csv_list(s: &str) -> Vec<String> {
    s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(str::to_string).collect()
}

fn effective_csv_list(raw: &str, imported: &Option<(String, Vec<String>)>) -> Vec<String> {
    if let Some((joined, items)) = imported
        && *joined == raw
    {
        return items.clone();
    }
    split_csv_list(raw)
}

fn build_query_params(st: &State) -> Value {
    let mut map = serde_json::Map::new();
    match st.mode {
        ExtractMode::Blocks => {
            let b = st.blocks.trim();
            map.insert("blocks".into(), json!(if b.is_empty() { "*" } else { b }));
            let t = st.tags.trim();
            map.insert("tags".into(), json!(if t.is_empty() { "*" } else { t }));
        }
        ExtractMode::Entities => {
            let ty = st.types.trim();
            map.insert("types".into(), json!(if ty.is_empty() { "*" } else { ty }));
            let ly = st.layers.trim();
            if !ly.is_empty() && ly != "*" {
                map.insert("layers".into(), json!(ly));
            }
            let b = st.blocks.trim();
            if !b.is_empty() && b != "*" {
                map.insert("blocks".into(), json!(b));
            }
            let t = st.tags.trim();
            if !t.is_empty() && t != "*" {
                map.insert("tags".into(), json!(t));
            }
        }
    }
    if st.scope == Scope::Selection && !st.selected_handles.is_empty() {
        map.insert("handles".into(), json!(st.selected_handles));
    }
    if st.nested {
        map.insert("nested".into(), json!(true));
    }
    map.insert("combine".into(), json!(st.combine));
    if st.totals_row {
        map.insert("totalsRow".into(), json!(true));
    }
    let props = effective_csv_list(&st.properties, &st.imported_properties);
    if !props.is_empty() {
        map.insert("properties".into(), json!(props));
    }
    let filters: Vec<ExtractionFilter> = st
        .filters
        .iter()
        .filter(|f| !f.property.trim().is_empty() && !f.op.trim().is_empty())
        .map(|f| ExtractionFilter { property: f.property.trim().into(), op: f.op.trim().into(), value: f.value.clone() })
        .collect();
    if !filters.is_empty() {
        map.insert("filters".into(), json!(filters));
    }
    let group_by = effective_csv_list(&st.group_by, &st.imported_group_by);
    if !group_by.is_empty() {
        map.insert("groupBy".into(), json!(group_by));
    }
    let aggs: Vec<ExtractionAggregate> = st
        .aggregates
        .iter()
        .filter(|a| !a.op.trim().is_empty())
        .map(|a| ExtractionAggregate {
            column: if a.column.trim().is_empty() { "*".into() } else { a.column.trim().into() },
            op: a.op.trim().into(),
            alias: (!a.alias.trim().is_empty()).then(|| a.alias.trim().to_string()),
        })
        .collect();
    if !aggs.is_empty() {
        map.insert("aggregates".into(), json!(aggs));
    }
    let mut sort_list = Vec::new();
    if !st.sort_column.trim().is_empty() {
        sort_list.push(ExtractionSort { column: st.sort_column.trim().into(), desc: st.sort_desc });
    }
    sort_list.extend(st.extra_sort.iter().filter(|s| !s.column.trim().is_empty()).cloned());
    if !sort_list.is_empty() {
        map.insert("sortBy".into(), json!(sort_list));
    }
    Value::Object(map)
}

fn cell_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// Run a non-mutating preview extraction and cache up to 200 rows in `app.extract_dlg`.
pub fn run_preview(app: &mut CadApp) -> bool {
    if !on_its_drawing(app) {
        app.extract_dlg.error = Some(crate::tl!("Data Extraction was opened on another drawing; reopen it.").to_string());
        return false;
    }
    let params = build_query_params(&app.extract_dlg);
    match app.session.execute("dataextraction", &params) {
        Ok(v) => {
            let cols: Vec<String> =
                v["columns"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
            let all_rows = v["rows"].as_array().cloned().unwrap_or_default();
            let total = all_rows.len();
            let preview: Vec<Vec<String>> =
                all_rows.into_iter().take(200).map(|r| r.as_array().map(|cells| cells.iter().map(cell_text).collect()).unwrap_or_default()).collect();
            app.extract_dlg.preview_columns = cols;
            app.extract_dlg.preview_rows = preview;
            app.extract_dlg.preview_total_rows = total;
            app.extract_dlg.error = None;
            true
        }
        Err(e) => {
            app.extract_dlg.error = Some(e.to_string());
            false
        }
    }
}

fn load_dxe_from_disk(app: &mut CadApp, path: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        app.extract_dlg.error = Some(crate::tl!("Templates cannot be read from disk in the browser.").to_string());
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let p = std::path::Path::new(path.trim());
        if let Err(e) = cadcraft_engine::file_access::check_read(p) {
            app.extract_dlg.error = Some(e);
            return;
        }
        let Ok(meta) = std::fs::metadata(p) else {
            app.extract_dlg.error = Some(format!("Cannot read template metadata: {}", p.display()));
            return;
        };
        if !meta.is_file() {
            app.extract_dlg.error = Some(format!("Not a regular file: {}", p.display()));
            return;
        }
        let Ok(file) = std::fs::File::open(p) else {
            app.extract_dlg.error = Some(format!("Cannot open template: {}", p.display()));
            return;
        };
        let mut buf = Vec::new();
        if let Err(e) = file.take(MAX_DXE_BYTES + 1).read_to_end(&mut buf) {
            app.extract_dlg.error = Some(format!("Failed reading template: {e}"));
            return;
        }
        if buf.len() as u64 > MAX_DXE_BYTES {
            app.extract_dlg.error = Some("Template exceeds 1 MiB limit.".into());
            return;
        }
        match serde_json::from_slice::<DxeFile>(&buf) {
            Ok(tpl) if tpl.version == 1 => {
                app.extract_dlg.apply_spec(&tpl.spec);
                app.extract_dlg.error = None;
                app.extract_dlg.status = Some(format!("Loaded template: {}", p.display()));
            }
            Ok(tpl) => app.extract_dlg.error = Some(format!("Unsupported .dxe version: {}", tpl.version)),
            Err(e) => app.extract_dlg.error = Some(format!("Invalid .dxe template: {e}")),
        }
    }
}

/// Draw the Data Extraction Wizard window while `app.ui.dialog == Some("dataextraction")`.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    if app.extract_dlg.uid.is_none() {
        app.extract_dlg.uid = app.session.state().ok().map(|s| s.uid);
    }
    if !on_its_drawing(app) {
        app.extract_dlg.reset();
        *open = false;
        return;
    }

    let tokens = Tokens::get();
    let mut action = Action::None;
    let mut next_step: Option<WizardStep> = None;
    let mut finish = false;
    let mut cancel = false;

    egui::Window::new(crate::tl!("Data Extraction Wizard"))
        .id(egui::Id::unique("dataextraction_wizard"))
        .open(open)
        .resizable(true)
        .default_width(640.0)
        .default_height(460.0)
        .show(ctx, |ui| {
            let st = &mut app.extract_dlg;
            draw_step_tabs(ui, st.step, &mut next_step);
            ui.separator();

            egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| match st.step {
                WizardStep::Source => draw_source_step(ui, st, &mut action),
                WizardStep::Query => draw_query_step(ui, st),
                WizardStep::Preview => draw_preview_step(ui, st, &mut action),
                WizardStep::Output => draw_output_step(ui, st, &mut action),
            });

            if let Some(msg) = &st.status {
                ui.add_space(4.0);
                ui.colored_label(tokens.text_dim, msg);
            }
            if let Some(err) = &st.error {
                ui.add_space(4.0);
                ui.colored_label(tokens.warn, err);
            }

            ui.add_space(6.0);
            ui.separator();
            draw_footer(ui, st, &mut next_step, &mut finish, &mut cancel);
        });

    if crate::framework::escape_pressed(ctx) {
        cancel = true;
    }

    if let Some(target) = next_step {
        app.extract_dlg.step = target;
        if target == WizardStep::Preview {
            run_preview(app);
        }
    }

    handle_action(app, action);

    let finish_ok = finish && confirm(app);
    if cancel || finish_ok {
        *open = false;
    }
    if !*open {
        app.extract_dlg.instance_id = app.extract_dlg.instance_id.wrapping_add(1).max(1);
    }
}

fn draw_step_tabs(ui: &mut egui::Ui, current: WizardStep, next_step: &mut Option<WizardStep>) {
    ui.horizontal(|ui| {
        for s in [WizardStep::Source, WizardStep::Query, WizardStep::Preview, WizardStep::Output] {
            if ui.selectable_label(current == s, crate::i18n::t(s.label())).clicked() {
                *next_step = Some(s);
            }
        }
    });
}

fn draw_source_step(ui: &mut egui::Ui, st: &mut State, action: &mut Action) {
    ui.heading(crate::tl!("Load .dxe Template (Optional)"));
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut st.template_load_path).desired_width(340.0).hint_text("template.dxe"));
        if ui.button("…").clicked() {
            *action = Action::BrowseTemplateLoad;
        }
        if ui.add_enabled(!st.template_load_path.trim().is_empty(), egui::Button::new(crate::tl!("Load"))).clicked() {
            *action = Action::LoadTemplate;
        }
    });

    ui.add_space(8.0);
    ui.heading(crate::tl!("What to Extract"));
    let mut next_mode = st.mode;
    ui.horizontal(|ui| {
        ui.radio_value(&mut next_mode, ExtractMode::Blocks, crate::tl!("Block References & Attributes"));
        ui.radio_value(&mut next_mode, ExtractMode::Entities, crate::tl!("All / Selected Entity Types"));
    });
    st.set_mode(next_mode);
    ui.horizontal(|ui| {
        ui.radio_value(&mut st.scope, Scope::EntireDrawing, crate::tl!("Entire drawing"));
        let sel_label = format!("Current selection ({})", st.selected_handles.len());
        ui.add_enabled_ui(!st.selected_handles.is_empty(), |ui| {
            ui.radio_value(&mut st.scope, Scope::Selection, sel_label);
        });
    });

    ui.add_space(6.0);
    match st.mode {
        ExtractMode::Blocks => {
            egui::Grid::new("dx_src_blocks").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label(crate::tl!("Block filter"));
                ui.add(egui::TextEdit::singleline(&mut st.blocks).desired_width(280.0));
                ui.end_row();
                ui.label(crate::tl!("Attribute tags"));
                ui.add(egui::TextEdit::singleline(&mut st.tags).desired_width(280.0));
                ui.end_row();
            });
        }
        ExtractMode::Entities => {
            egui::Grid::new("dx_src_ents").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label(crate::tl!("Object types"));
                ui.add(egui::TextEdit::singleline(&mut st.types).desired_width(300.0));
                ui.end_row();
                ui.label(crate::tl!("Layer filter"));
                ui.add(egui::TextEdit::singleline(&mut st.layers).desired_width(300.0));
                ui.end_row();
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(crate::tl!("Quick add:"));
                for ty in ["Line", "Polyline", "Circle", "Arc", "Hatch", "Block Reference"] {
                    if ui.small_button(ty).clicked() {
                        append_token(&mut st.types, ty);
                    }
                }
            });
        }
    }
    ui.checkbox(&mut st.nested, crate::tl!("Include nested blocks"));
}

fn draw_query_step(ui: &mut egui::Ui, st: &mut State) {
    ui.heading(crate::tl!("Columns, Grouping & Filters"));
    egui::Grid::new("dx_query_top").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label(crate::tl!("Properties / Tags"));
        if ui.add(egui::TextEdit::singleline(&mut st.properties).desired_width(340.0).hint_text("Type, Layer, Length, Area")).changed() {
            st.imported_properties = None;
        }
        ui.end_row();
        ui.label(crate::tl!("Group by"));
        if ui.add(egui::TextEdit::singleline(&mut st.group_by).desired_width(340.0).hint_text("Layer, Name")).changed() {
            st.imported_group_by = None;
        }
        ui.end_row();
        ui.label(crate::tl!("Sort by column"));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut st.sort_column).desired_width(220.0));
            ui.checkbox(&mut st.sort_desc, crate::tl!("Descending"));
        });
        ui.end_row();
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(crate::tl!("Add column:"));
        for col in ["Type", "Layer", "Length", "Area", "Name", "Handle", "Parent", "Depth"] {
            if ui.small_button(col).clicked() {
                if let Some((joined, items)) = &mut st.imported_properties
                    && *joined == st.properties
                {
                    if !items.iter().any(|p| p.trim().eq_ignore_ascii_case(col)) {
                        items.push(col.to_string());
                    }
                    append_token(&mut st.properties, col);
                    *joined = st.properties.clone();
                } else {
                    append_token(&mut st.properties, col);
                    st.imported_properties = None;
                }
            }
        }
    });
    ui.horizontal(|ui| {
        ui.checkbox(&mut st.combine, crate::tl!("Combine identical rows"));
        ui.checkbox(&mut st.totals_row, crate::tl!("Include totals row (=Sum)"));
    });

    ui.add_space(6.0);
    draw_filters_editor(ui, &mut st.filters);
    ui.add_space(6.0);
    draw_aggregates_editor(ui, &mut st.aggregates);
}

fn draw_filters_editor(ui: &mut egui::Ui, filters: &mut Vec<FilterRow>) {
    ui.horizontal(|ui| {
        ui.label(crate::tl!("Filters"));
        if ui.small_button("+ Add Filter").clicked() && filters.len() < 20 {
            filters.push(FilterRow::default());
        }
    });
    let mut remove_idx: Option<usize> = None;
    for (idx, f) in filters.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut f.property).desired_width(130.0).hint_text("Property"));
            egui::ComboBox::from_id_salt(("dx_f_op", idx)).width(65.0).selected_text(&f.op).show_ui(ui, |ui| {
                for op in ["=", "!=", ">", "<", "*"] {
                    ui.selectable_value(&mut f.op, op.to_string(), op);
                }
            });
            ui.add(egui::TextEdit::singleline(&mut f.value).desired_width(140.0).hint_text("Value"));
            if ui.small_button("×").clicked() {
                remove_idx = Some(idx);
            }
        });
    }
    if let Some(i) = remove_idx {
        filters.remove(i);
    }
}

fn draw_aggregates_editor(ui: &mut egui::Ui, aggregates: &mut Vec<AggRow>) {
    ui.horizontal(|ui| {
        ui.label(crate::tl!("Aggregates"));
        if ui.small_button("+ Add Aggregate").clicked() && aggregates.len() < 20 {
            aggregates.push(AggRow::default());
        }
    });
    let mut remove_idx: Option<usize> = None;
    for (idx, a) in aggregates.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt(("dx_a_op", idx)).width(80.0).selected_text(&a.op).show_ui(ui, |ui| {
                for op in ["sum", "avg", "min", "max", "count"] {
                    ui.selectable_value(&mut a.op, op.to_string(), op);
                }
            });
            ui.add(egui::TextEdit::singleline(&mut a.column).desired_width(120.0).hint_text("Column"));
            ui.add(egui::TextEdit::singleline(&mut a.alias).desired_width(140.0).hint_text("Alias (optional)"));
            if ui.small_button("×").clicked() {
                remove_idx = Some(idx);
            }
        });
    }
    if let Some(i) = remove_idx {
        aggregates.remove(i);
    }
}

fn draw_preview_step(ui: &mut egui::Ui, st: &State, action: &mut Action) {
    ui.horizontal(|ui| {
        ui.heading(crate::tl!("Preview"));
        if ui.button(crate::tl!("Refresh Preview")).clicked() {
            *action = Action::RefreshPreview;
        }
        ui.label(format!("Showing {} of {} row(s)", st.preview_rows.len(), st.preview_total_rows));
    });
    if st.preview_columns.is_empty() {
        ui.label(crate::tl!("No preview data yet. Click Refresh Preview."));
        return;
    }
    egui::ScrollArea::horizontal().show(ui, |ui| {
        egui::Grid::new("dx_preview_grid").striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
            for col in &st.preview_columns {
                ui.strong(col);
            }
            ui.end_row();
            for row in &st.preview_rows {
                for cell in row {
                    ui.label(cell);
                }
                ui.end_row();
            }
        });
    });
}

fn draw_output_step(ui: &mut egui::Ui, st: &mut State, action: &mut Action) {
    ui.heading(crate::tl!("Output Targets"));
    ui.checkbox(&mut st.insert_table, crate::tl!("Insert drawing TABLE entity"));
    ui.add_enabled_ui(st.insert_table || st.save_template, |ui| {
        ui.horizontal(|ui| {
            ui.label(crate::tl!("Table title"));
            ui.add(egui::TextEdit::singleline(&mut st.table_title).desired_width(260.0).hint_text("BOM / Schedule"));
        });
    });
    ui.add_enabled_ui(st.insert_table, |ui| {
        egui::Grid::new("dx_out_tbl").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label(crate::tl!("Insertion point (X, Y)"));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut st.at_x).desired_width(90.0));
                ui.label(",");
                ui.add(egui::TextEdit::singleline(&mut st.at_y).desired_width(90.0));
            });
            ui.end_row();
        });
        let can_link = !(st.scope == Scope::Selection && !st.selected_handles.is_empty());
        ui.add_enabled(can_link, egui::Checkbox::new(&mut st.live_link, crate::tl!("Live linked BOM (auto-refresh via DATALINKUPDATE)")));
    });

    ui.add_space(6.0);
    ui.checkbox(&mut st.export_file, crate::tl!("Export to spreadsheet / CSV (.xlsx, .csv, .tsv)"));
    ui.add_enabled_ui(st.export_file, |ui| {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut st.file_path).desired_width(340.0).hint_text("extraction.xlsx"));
            if ui.button("…").clicked() {
                *action = Action::BrowseFileSave;
            }
        });
        ui.horizontal(|ui| {
            ui.label(crate::tl!("Worksheet name (.xlsx)"));
            ui.add(egui::TextEdit::singleline(&mut st.sheet_name).desired_width(180.0));
        });
    });

    ui.add_space(6.0);
    ui.checkbox(&mut st.save_template, crate::tl!("Save reusable .dxe extraction template"));
    ui.add_enabled_ui(st.save_template, |ui| {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut st.template_save_path).desired_width(340.0).hint_text("schedule.dxe"));
            if ui.button("…").clicked() {
                *action = Action::BrowseTemplateSave;
            }
        });
    });
}

fn draw_footer(ui: &mut egui::Ui, st: &State, next_step: &mut Option<WizardStep>, finish: &mut bool, cancel: &mut bool) {
    ui.horizontal(|ui| {
        let back = match st.step {
            WizardStep::Source => None,
            WizardStep::Query => Some(WizardStep::Source),
            WizardStep::Preview => Some(WizardStep::Query),
            WizardStep::Output => Some(WizardStep::Preview),
        };
        let next = match st.step {
            WizardStep::Source => Some(WizardStep::Query),
            WizardStep::Query => Some(WizardStep::Preview),
            WizardStep::Preview => Some(WizardStep::Output),
            WizardStep::Output => None,
        };
        if let Some(prev) = back
            && ui.button(crate::tl!("Back")).clicked()
        {
            *next_step = Some(prev);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(crate::tl!("Cancel")).clicked() {
                *cancel = true;
            }
            if let Some(nxt) = next {
                if ui.button(crate::tl!("Next")).clicked() {
                    *next_step = Some(nxt);
                }
            } else {
                let can_finish = st.insert_table
                    || (st.export_file && !st.file_path.trim().is_empty())
                    || (st.save_template && !st.template_save_path.trim().is_empty());
                if ui.add_enabled(can_finish, egui::Button::new(crate::tl!("Finish"))).clicked() {
                    *finish = true;
                }
            }
        });
    });
}

fn append_token(list: &mut String, tok: &str) {
    if list.trim().is_empty() || list.trim() == "*" {
        *list = tok.to_string();
    } else if !list.split(',').any(|p| p.trim().eq_ignore_ascii_case(tok)) {
        list.push_str(", ");
        list.push_str(tok);
    }
}

fn is_current_picker(app: &CadApp, expected_id: u64, expected_uid: Option<u64>) -> bool {
    app.extract_dlg.instance_id == expected_id && (expected_uid.is_none() || app.session.state().ok().map(|s| s.uid) == expected_uid)
}

fn apply_picked_template_load(app: &mut CadApp, expected_id: u64, expected_uid: Option<u64>, path: String) {
    if !is_current_picker(app, expected_id, expected_uid) {
        return;
    }
    app.extract_dlg.template_load_path = path.clone();
    load_dxe_from_disk(app, &path);
}

fn apply_picked_file_save(app: &mut CadApp, expected_id: u64, expected_uid: Option<u64>, path: String) {
    if !is_current_picker(app, expected_id, expected_uid) {
        return;
    }
    app.extract_dlg.file_path = path;
    app.extract_dlg.error = None;
}

fn apply_picked_template_save(app: &mut CadApp, expected_id: u64, expected_uid: Option<u64>, path: String) {
    if !is_current_picker(app, expected_id, expected_uid) {
        return;
    }
    app.extract_dlg.template_save_path = path;
    app.extract_dlg.error = None;
}

fn handle_action(app: &mut CadApp, action: Action) {
    let expected_id = app.extract_dlg.instance_id;
    let expected_uid = app.extract_dlg.uid;
    match action {
        Action::None => {}
        Action::RefreshPreview => {
            run_preview(app);
        }
        Action::LoadTemplate => {
            let p = app.extract_dlg.template_load_path.clone();
            load_dxe_from_disk(app, &p);
        }
        Action::BrowseTemplateLoad => {
            let _ = app.pick_then(crate::Pick::Open, move |app, path| {
                apply_picked_template_load(app, expected_id, expected_uid, path);
                Ok(Value::Null)
            });
        }
        Action::BrowseFileSave => {
            let suggested = if app.extract_dlg.file_path.trim().is_empty() {
                "extraction.xlsx".to_string()
            } else {
                app.extract_dlg.file_path.trim().to_string()
            };
            let _ = app.pick_then(crate::Pick::Save(suggested), move |app, path| {
                apply_picked_file_save(app, expected_id, expected_uid, path);
                Ok(Value::Null)
            });
        }
        Action::BrowseTemplateSave => {
            let suggested = if app.extract_dlg.template_save_path.trim().is_empty() {
                "extraction.dxe".to_string()
            } else {
                app.extract_dlg.template_save_path.trim().to_string()
            };
            let _ = app.pick_then(crate::Pick::Save(suggested), move |app, path| {
                apply_picked_template_save(app, expected_id, expected_uid, path);
                Ok(Value::Null)
            });
        }
    }
}

/// Execute `DATAEXTRACTION` from the wizard state; returns `true` when it succeeds and the dialog
/// may close.
pub fn confirm(app: &mut CadApp) -> bool {
    if !on_its_drawing(app) {
        app.extract_dlg.error = Some(crate::tl!("Data Extraction was opened on another drawing; reopen it.").to_string());
        return false;
    }
    let mut params = build_query_params(&app.extract_dlg);
    let Some(map) = params.as_object_mut() else { return false };

    if app.extract_dlg.insert_table {
        let Ok(x) = app.extract_dlg.at_x.trim().parse::<f64>().map(|v| if v.is_finite() { v } else { f64::NAN }) else {
            app.extract_dlg.error = Some(crate::tl!("Invalid insertion X coordinate.").to_string());
            return false;
        };
        let Ok(y) = app.extract_dlg.at_y.trim().parse::<f64>().map(|v| if v.is_finite() { v } else { f64::NAN }) else {
            app.extract_dlg.error = Some(crate::tl!("Invalid insertion Y coordinate.").to_string());
            return false;
        };
        if !x.is_finite() || !y.is_finite() {
            app.extract_dlg.error = Some(crate::tl!("Insertion coordinates must be finite numbers.").to_string());
            return false;
        }
        map.insert("at".into(), json!([x, y]));
        let selection_scoped = app.extract_dlg.scope == Scope::Selection && !app.extract_dlg.selected_handles.is_empty();
        if app.extract_dlg.live_link && !selection_scoped {
            map.insert("link".into(), json!(true));
        }
    }
    if (app.extract_dlg.insert_table || app.extract_dlg.save_template) && !app.extract_dlg.table_title.trim().is_empty() {
        map.insert("title".into(), json!(app.extract_dlg.table_title.trim()));
    }
    if app.extract_dlg.export_file {
        let file = app.extract_dlg.file_path.trim();
        if file.is_empty() {
            app.extract_dlg.error = Some(crate::tl!("An output file path is required.").to_string());
            return false;
        }
        map.insert("file".into(), json!(file));
        if !app.extract_dlg.sheet_name.trim().is_empty() {
            map.insert("sheet".into(), json!(app.extract_dlg.sheet_name.trim()));
        }
    }
    if app.extract_dlg.save_template {
        let tpl = app.extract_dlg.template_save_path.trim();
        if tpl.is_empty() {
            app.extract_dlg.error = Some(crate::tl!("A template file path is required.").to_string());
            return false;
        }
        map.insert("saveTemplate".into(), json!(tpl));
    }

    match app.run("dataextraction", params) {
        Ok(v) => {
            let n = v["rows"].as_array().map_or(0, Vec::len);
            app.session.echo(format!("{n} row{} extracted.", if n == 1 { "" } else { "s" }));
            app.extract_dlg.error = None;
            true
        }
        Err(e) => {
            app.extract_dlg.error = Some(e);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use cadcraft_engine::Session;
    use serde_json::{Value, json};

    use super::*;
    use crate::Services;

    fn app_with_sample() -> CadApp {
        let mut s = Session::new();
        s.execute("attdef", &json!({ "tag": "PART", "default": "V-1", "at": [0, 0], "height": 0.5 })).unwrap();
        s.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap();
        let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
        s.execute("block", &json!({ "name": "VALVE", "base": [0, 0], "handles": hs, "keep": "delete" })).unwrap();
        s.execute("insert", &json!({ "name": "VALVE", "at": [0, 0], "attribs": { "PART": "V-1" } })).unwrap();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.set_selection(Vec::new());
        CadApp::new(s, Services::default())
    }

    #[test]
    fn route_opens_wizard_only_without_json_params() {
        let mut app = app_with_sample();
        assert!(route(&mut app, "dataextraction", &json!({ "blocks": "*" })).is_none());
        assert_eq!(app.ui.dialog, None);
        assert!(route(&mut app, "dx", &Value::Null).is_some());
        assert_eq!(app.ui.dialog.as_deref(), Some("dataextraction"));
    }

    #[test]
    fn preview_and_confirm_insert_live_linked_bom_table() {
        let mut app = app_with_sample();
        route(&mut app, "dataextraction", &Value::Null);
        app.extract_dlg.blocks = "VALVE".into();
        app.extract_dlg.totals_row = true;
        assert!(run_preview(&mut app));
        assert_eq!(app.extract_dlg.preview_columns, vec!["Count", "Name", "PART"]);
        assert_eq!(app.extract_dlg.preview_total_rows, 2);

        app.extract_dlg.table_title = "Valve BOM".into();
        app.extract_dlg.at_x = "20".into();
        app.extract_dlg.at_y = "20".into();
        app.extract_dlg.live_link = true;
        assert!(confirm(&mut app));
        let has_live_table = app
            .session
            .doc()
            .unwrap()
            .model
            .iter()
            .any(|e| matches!(&e.kind, cadcraft_doc::EntityKind::Table(t) if t.data_link.as_ref().is_some_and(|l| l.extraction.is_some())));
        assert!(has_live_table);
    }

    #[test]
    fn headless_dialog_renders_all_four_steps_and_closes_on_drawing_switch() {
        let mut app = app_with_sample();
        route(&mut app, "dataextraction", &Value::Null);
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        for step in [WizardStep::Source, WizardStep::Query, WizardStep::Preview, WizardStep::Output] {
            app.extract_dlg.step = step;
            let mut open = true;
            let mut out = ctx.run_ui(Default::default(), |ctx| dialog(&mut app, ctx, &mut open));
            out.textures_delta.clear();
            assert!(open);
        }
        // Switching drawing resets and closes the wizard cleanly.
        app.session.new_drawing(false);
        let mut open = true;
        let mut out = ctx.run_ui(Default::default(), |ctx| dialog(&mut app, ctx, &mut open));
        out.textures_delta.clear();
        assert!(!open);
    }

    #[test]
    fn apply_spec_preserves_multi_sort_and_entity_block_filter() {
        let spec = DataExtractionSpec {
            blocks: Some("VALVE*".into()),
            types: Some("Insert".into()),
            sort_by: vec![ExtractionSort { column: "Layer".into(), desc: false }, ExtractionSort { column: "Length".into(), desc: true }],
            ..Default::default()
        };
        let mut st = State::default();
        st.apply_spec(&spec);
        assert_eq!(st.mode, ExtractMode::Entities);
        let params = build_query_params(&st);
        assert_eq!(params["blocks"], json!("VALVE*"));
        assert_eq!(params["sortBy"], json!([{ "column": "Layer", "desc": false }, { "column": "Length", "desc": true }]));
    }

    #[test]
    fn apply_spec_preserves_comma_names_until_edited_and_mode_switch_clears_hidden_blocks() {
        let spec =
            DataExtractionSpec { properties: vec!["Size, Spec".into(), "Length".into()], group_by: vec!["Dept, Area".into()], ..Default::default() };
        let mut st = State::default();
        st.apply_spec(&spec);
        let p = build_query_params(&st);
        assert_eq!(p["properties"], json!(["Size, Spec", "Length"]));
        assert_eq!(p["groupBy"], json!(["Dept, Area"]));

        // User edit clears the preserved raw vector and falls back to CSV splitting.
        st.properties = "Layer, Area".into();
        let p2 = build_query_params(&st);
        assert_eq!(p2["properties"], json!(["Layer", "Area"]));
        assert_eq!(p2["groupBy"], json!(["Dept, Area"]));

        // Manual switch from Blocks -> Entities resets hidden block/tag filters.
        let mut app = app_with_sample();
        route(&mut app, "dataextraction", &Value::Null);
        app.extract_dlg.set_mode(ExtractMode::Blocks);
        app.extract_dlg.blocks = "VALVE".into();
        app.extract_dlg.tags = "PART".into();
        app.extract_dlg.set_mode(ExtractMode::Entities);
        assert_eq!(app.extract_dlg.blocks, "*");
        assert_eq!(app.extract_dlg.tags, "*");
        let eq = build_query_params(&app.extract_dlg);
        assert!(eq.get("blocks").is_none());
        assert!(eq.get("tags").is_none());

        // Stale picker callback from an older wizard instance is ignored after reset().
        let old_id = app.extract_dlg.instance_id;
        let old_uid = app.extract_dlg.uid;
        route(&mut app, "dataextraction", &Value::Null);
        assert_ne!(app.extract_dlg.instance_id, old_id);
        apply_picked_file_save(&mut app, old_id, old_uid, "stale.xlsx".into());
        assert!(app.extract_dlg.file_path.is_empty());

        // Current instance accepts picker callback.
        let cur_id = app.extract_dlg.instance_id;
        let cur_uid = app.extract_dlg.uid;
        apply_picked_file_save(&mut app, cur_id, cur_uid, "bom.xlsx".into());
        assert_eq!(app.extract_dlg.file_path, "bom.xlsx");
    }

    #[test]
    fn confirm_saves_table_title_in_template_even_without_inserting_table() {
        let dir = std::env::temp_dir().join(format!("cadcraft-dxdlg-title-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tpl = dir.join("sched.dxe");

        let mut app = app_with_sample();
        route(&mut app, "dataextraction", &Value::Null);
        app.extract_dlg.insert_table = false;
        app.extract_dlg.save_template = true;
        app.extract_dlg.template_save_path = tpl.to_str().unwrap().to_string();
        app.extract_dlg.table_title = "Valve Schedule".into();
        assert!(confirm(&mut app), "{:?}", app.extract_dlg.error);

        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&tpl).unwrap()).unwrap();
        assert_eq!(raw["spec"]["title"], json!("Valve Schedule"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
