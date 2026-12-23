//! Native, dockable linetype manager. All document edits go through engine commands.

use cadcraft_doc::Linetype;
use egui::{RichText, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};

use crate::{CadApp, Pick};

const STATE: &str = "linetype_manager_panel";

#[derive(Clone, Default)]
struct State {
    drawing: Option<u64>,
    selected: String,
    search: String,
    descending: bool,
    editor: Option<Editor>,
    message: Option<String>,
}

#[derive(Clone)]
enum Editor {
    New { name: String, description: String, pattern: String },
    Edit { original: Linetype, description: String, pattern: String },
    Rename { original: Linetype, name: String },
    Delete(String),
}

struct Action {
    cmd: &'static str,
    params: Value,
    select: Option<String>,
    close_editor: bool,
}

impl Action {
    fn new(cmd: &'static str, params: Value) -> Self {
        Self { cmd, params, select: None, close_editor: false }
    }

    fn select(mut self, name: String) -> Self {
        self.select = Some(name);
        self
    }

    fn finish(mut self) -> Self {
        self.close_editor = true;
        self
    }
}

fn reserved(name: &str) -> bool {
    ["ByLayer", "ByBlock", "Continuous"].iter().any(|n| name.eq_ignore_ascii_case(n))
}

fn exact_name(name: &str) -> bool {
    !name.trim().is_empty() && name.trim() == name && !name.contains([',', '*', '?'])
}

fn complex(lt: &Linetype) -> bool {
    lt.pattern.iter().any(|e| e.shape.is_some() || e.text.is_some() || e.style.is_some())
}

fn pattern_text(lt: &Linetype) -> String {
    lt.pattern.iter().map(|el| el.length.to_string()).collect::<Vec<_>>().join(", ")
}

fn pattern_values(text: &str) -> Option<Vec<f64>> {
    let values: Vec<f64> = text.split(',').map(|s| s.trim().parse::<f64>().ok()).collect::<Option<_>>()?;
    let total: f64 = values.iter().map(|v| v.abs()).sum();
    (!values.is_empty()
        && values.len() <= 128
        && values.iter().all(|v| v.is_finite() && v.abs() <= 1e12)
        && values.iter().any(|v| *v >= 0.0)
        && total > 1e-12)
        .then_some(values)
}

fn text_field(ui: &mut egui::Ui, label: &str, text: &mut String, limit: usize) -> egui::Response {
    let label = ui.label(label);
    ui.add(egui::TextEdit::singleline(text).char_limit(limit).desired_width(ui.available_width())).labelled_by(label.id)
}

/// The drawing renderer supplies the motif, normalized to fit this sample. This does not
/// modify (or pretend to measure) the drawing's linetype scale.
fn preview(ui: &mut egui::Ui, drawing: &cadcraft_doc::Drawing, lt: &Linetype) {
    let strokes = cadcraft_render::linetype_preview(drawing, lt);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().max(1.0), 72.0), Sense::hover());
    let mut min_y = 0.0_f64;
    let mut max_y = 0.0_f64;
    for p in strokes.iter().flatten().filter(|p| p.x.is_finite() && p.y.is_finite()) {
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    let height = max_y - min_y;
    if !height.is_finite() || height > 1e12 {
        ui.label(crate::tl!("No pattern preview available."));
        return;
    }
    let k = (f64::from(rect.width().max(1.0)) / 120.0).min(f64::from(rect.height() - 6.0) / height.max(1.0));
    let map =
        |p: cadcraft_geom::Vec2| pos2(rect.center().x + ((p.x - 60.0) * k) as f32, rect.center().y - ((p.y - (min_y + max_y) * 0.5) * k) as f32);
    let painter = ui.painter().with_clip_rect(rect);
    let stroke = Stroke::new(1.25, ui.visuals().text_color());
    for points in strokes.iter().take(4096) {
        if points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite() || p.x.abs() > 1e12 || p.y.abs() > 1e12) {
            continue;
        }
        let points: Vec<_> = points.iter().take(8192).map(|p| map(*p)).collect();
        if let [p] = points.as_slice() {
            painter.circle_filled(*p, 1.5, stroke.color);
        } else if points.len() >= 2 {
            painter.add(egui::Shape::line(points, stroke));
        }
    }
    if strokes.is_empty() {
        ui.label(crate::tl!("No pattern preview available."));
    }
}

fn editor(ui: &mut egui::Ui, editor: &mut Editor, drawing: &cadcraft_doc::Drawing) -> (Option<Action>, bool) {
    let mut action = None;
    let mut cancel = false;
    match editor {
        Editor::New { name, description, pattern } => {
            ui.heading(crate::tl!("New linetype"));
            text_field(ui, crate::tl!("Name"), name, 255);
            text_field(ui, crate::tl!("Description"), description, 255);
            text_field(ui, crate::tl!("Dash pattern"), pattern, 4096);
            ui.label(crate::tl!("Comma-separated lengths: positive = dash, negative = gap, zero = dot."));
            let parsed = pattern_values(pattern);
            let allowed = exact_name(name.trim()) && !reserved(name.trim()) && drawing.linetype(name.trim()).is_none();
            if ui.add_enabled(allowed && parsed.is_some(), egui::Button::new(crate::tl!("Create"))).clicked()
                && let Some(values) = parsed
            {
                let name = name.trim().to_string();
                action =
                    Some(Action::new("linetype", json!({"define":{"name":name,"description":description,"pattern":values}})).select(name).finish());
            }
        }
        Editor::Edit { original, description, pattern } => {
            ui.heading(crate::tl!("Edit linetype"));
            ui.label(&original.name);
            text_field(ui, crate::tl!("Description"), description, 255);
            let is_complex = complex(original);
            if is_complex {
                ui.label(crate::tl!("Complex pattern: only its description can be edited here."));
            } else {
                text_field(ui, crate::tl!("Dash pattern"), pattern, 4096);
                ui.label(crate::tl!("Comma-separated lengths: positive = dash, negative = gap, zero = dot."));
            }
            let parsed = pattern_values(pattern);
            let unchanged = drawing.linetype(&original.name) == Some(&*original);
            if !unchanged {
                ui.label(crate::tl!("The definition changed. Cancel and reopen the editor."));
            }
            if ui
                .add_enabled(
                    unchanged && (is_complex || parsed.is_some() || *pattern == pattern_text(original)),
                    egui::Button::new(crate::tl!("Apply")),
                )
                .clicked()
            {
                let mut define = json!({"name":original.name,"description":description,"replace":true});
                if !is_complex && *pattern != pattern_text(original) {
                    define["pattern"] = json!(parsed);
                }
                action = Some(Action::new("linetype", json!({"define":define})).finish());
            }
        }
        Editor::Rename { original, name } => {
            ui.heading(crate::tl!("Rename linetype"));
            ui.label(&original.name);
            text_field(ui, crate::tl!("New name"), name, 255);
            let target = name.trim();
            let allowed = exact_name(target)
                && !reserved(target)
                && target != original.name
                && drawing.linetype(&original.name) == Some(&*original)
                && (drawing.linetype(target).is_none() || target.eq_ignore_ascii_case(&original.name));
            if ui.add_enabled(allowed, egui::Button::new(crate::tl!("Rename"))).clicked() {
                action = Some(Action::new("rename", json!({"table":"linetype","from":original.name,"to":target})).select(target.into()).finish());
            }
        }
        Editor::Delete(name) => {
            ui.heading(crate::tl!("Delete linetype"));
            ui.label(name.as_str());
            ui.label(crate::tl!("Only unused linetypes can be deleted."));
            if ui.button(crate::tl!("Delete")).clicked() {
                action = Some(Action::new("linetype", json!({"delete":name})).finish());
            }
        }
    }
    if ui.button(crate::tl!("Cancel")).clicked() {
        cancel = true;
    }
    (action, cancel)
}

pub(crate) fn panel(app: &mut CadApp, ui: &mut egui::Ui, raised: bool) {
    let ctx = ui.ctx().clone();
    let Ok(drawing) = app.session.doc() else {
        ui.label(crate::tl!("Open a drawing first."));
        return;
    };
    let uid = app.session.state().ok().map(|s| s.uid);
    let current = drawing.header.str("CELTYPE", "ByLayer");
    let global = drawing.header.f64("LTSCALE", 1.0);
    let entity = drawing.header.f64("CELTSCALE", 1.0);
    let mut state: State = super::temp(&ctx, STATE).unwrap_or_default();
    let first = state.drawing != uid;
    if first {
        state = State { drawing: uid, selected: current.clone(), ..Default::default() };
    }
    let mut rows = vec![("ByLayer".to_string(), String::new()), ("ByBlock".to_string(), String::new())];
    rows.extend(
        drawing
            .linetypes
            .iter()
            .filter(|lt| !["ByLayer", "ByBlock"].iter().any(|n| lt.name.eq_ignore_ascii_case(n)))
            .map(|lt| (lt.name.clone(), lt.description.clone())),
    );
    if !rows.iter().any(|(n, _)| n.eq_ignore_ascii_case(&state.selected)) {
        state.selected = current.clone();
    }
    rows.sort_by_key(|(name, _)| name.to_ascii_lowercase());
    if state.descending {
        rows.reverse();
    }
    let mut library: Vec<_> =
        cadcraft_doc::library::standard_linetypes_for(drawing).into_iter().filter(|lt| drawing.linetype(&lt.name).is_none()).collect();
    library.sort_by_key(|lt| lt.name.to_ascii_lowercase());
    let mut action = None;
    let mut import = false;
    egui::ScrollArea::vertical().id_salt("linetype_manager").auto_shrink([false, false]).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("linetype_library").selected_text(crate::tl!("Load...")).show_ui(ui, |ui| {
                if library.is_empty() {
                    ui.label(crate::tl!("Every library linetype is loaded."));
                } else {
                    if ui.selectable_label(false, crate::tl!("All")).clicked() {
                        action = Some(Action::new("linetype", json!({"load":"*"})));
                    }
                    for lt in &library {
                        if ui.selectable_label(false, &lt.name).clicked() {
                            action = Some(Action::new("linetype", json!({"load":lt.name})).select(lt.name.clone()));
                        }
                    }
                }
            });
            if ui.add_enabled(app.services.pick_open.is_some(), egui::Button::new(crate::tl!("From File..."))).clicked() {
                import = true;
            }
            if ui.add_enabled(state.editor.is_none(), egui::Button::new(crate::tl!("New..."))).clicked() {
                state.editor = Some(Editor::New { name: String::new(), description: String::new(), pattern: "10, -5".into() });
                state.message = None;
            }
        });
        ui.label(crate::tf!("Current linetype: {name}", name = current));
        let search = text_field(ui, crate::tl!("Search linetypes"), &mut state.search, 255);
        if raised {
            search.request_focus();
        }
        if ui.button(if state.descending { crate::tl!("Name (Z–A)") } else { crate::tl!("Name (A–Z)") }).clicked() {
            state.descending = !state.descending;
        }
        let query = state.search.to_lowercase();
        egui::ScrollArea::vertical().id_salt("linetype_rows").max_height(180.0).auto_shrink([false, true]).show(ui, |ui| {
            for (name, description) in &rows {
                if !name.to_lowercase().contains(&query) && !description.to_lowercase().contains(&query) {
                    continue;
                }
                let selected = state.selected.eq_ignore_ascii_case(name);
                let label = if current.eq_ignore_ascii_case(name) { RichText::new(name).strong() } else { RichText::new(name) };
                let response = ui.add_enabled_ui(state.editor.is_none(), |ui| ui.selectable_label(selected, label)).inner.on_hover_text(description);
                if response.clicked() {
                    state.selected = name.clone();
                }
                if response.double_clicked() {
                    action = Some(Action::new("linetype", json!({"current":name})));
                }
            }
        });
        ui.separator();
        let lt = drawing.linetype(&state.selected);
        ui.label(RichText::new(&state.selected).strong());
        if let Some(lt) = lt.filter(|lt| !["ByLayer", "ByBlock"].iter().any(|n| lt.name.eq_ignore_ascii_case(n))) {
            ui.label(&lt.description);
            ui.label(crate::tl!("Pattern preview (normalized)"));
            preview(ui, drawing, lt);
            let period = lt.pattern_length() * global * entity;
            if period.is_finite() && period > 0.0 {
                ui.label(crate::tf!("Repeat length at these scales: {length}", length = super::fmt_num(period)));
            }
        }
        let editable = lt.is_some() && !reserved(&state.selected) && state.editor.is_none();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(state.editor.is_none() && !current.eq_ignore_ascii_case(&state.selected), egui::Button::new(crate::tl!("Set Current")))
                .clicked()
            {
                action = Some(Action::new("linetype", json!({"current":state.selected})));
            }
            if ui.add_enabled(editable, egui::Button::new(crate::tl!("Edit..."))).clicked()
                && let Some(lt) = lt
            {
                state.editor = Some(Editor::Edit { original: lt.clone(), description: lt.description.clone(), pattern: pattern_text(lt) });
                state.message = None;
            }
            if ui.add_enabled(editable, egui::Button::new(crate::tl!("Rename..."))).clicked()
                && let Some(lt) = lt
            {
                state.editor = Some(Editor::Rename { original: lt.clone(), name: lt.name.clone() });
                state.message = None;
            }
            if ui.add_enabled(editable && !current.eq_ignore_ascii_case(&state.selected), egui::Button::new(crate::tl!("Delete"))).clicked() {
                state.editor = Some(Editor::Delete(state.selected.clone()));
                state.message = None;
            }
        });
        if let Some(edit) = &mut state.editor {
            ui.separator();
            let (next, cancel) = editor(ui, edit, drawing);
            if next.is_some() {
                action = next;
            }
            if cancel {
                state.editor = None;
                state.message = None;
            }
        }
        if let Some(message) = &state.message {
            ui.label(message);
        }
        ui.separator();
        let label = ui.label(crate::tl!("Global scale factor"));
        if let Some(v) = super::num_field(ui, "global_linetype_scale", global, Some(label.id)).filter(|v| *v > 0.0) {
            action = Some(Action::new("ltscale", json!({"scale":v})));
        }
        let label = ui.label(crate::tl!("Current object scale"));
        if let Some(v) = super::num_field(ui, "current_linetype_scale", entity, Some(label.id)).filter(|v| *v > 0.0) {
            action = Some(Action::new("setvar", json!({"name":"CELTSCALE","value":v})));
        }
    });
    if let Some(action) = action {
        match app.run(action.cmd, action.params) {
            Ok(_) => {
                if let Some(name) = action.select {
                    state.selected = name;
                }
                if action.close_editor {
                    state.editor = None;
                }
                state.message = None;
            }
            Err(error) => state.message = Some(error),
        }
    }
    if import {
        let _ = app.pick_then(Pick::Open, |app, path| app.run("linetype", json!({"load":"*","file":path})));
    }
    super::set_temp(&ctx, STATE, state);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linetype_manager_pattern_validation() {
        assert_eq!(pattern_values("10, -5, 0"), Some(vec![10.0, -5.0, 0.0]));
        for bad in ["", "0,0", "-2,-2", "NaN,1", "inf,-2", "1,,2"] {
            assert_eq!(pattern_values(bad), None);
        }
        assert!(!exact_name("*"));
        assert!(!exact_name("A,B"));
    }
}
