//! Native, dockable linetype manager. All document edits go through engine commands.

use std::sync::{Arc, Weak};

use cadcraft_doc::{Drawing, Linetype};
use craft::ui::buttons::Button;
use craft::ui::contract::{Props as _, Show, ShowContainer, Trigger};
use craft::ui::display::Text;
use craft::ui::menu::{Menu, MenuItem};
use egui::{RichText, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};

use crate::{CadApp, Pick};

const STATE: &str = "linetype_manager_panel";

#[derive(Clone, Default)]
struct State {
    drawing: Option<(u64, u64)>,
    epoch: u64,
    global_draft: Option<String>,
    current_draft: Option<String>,
    selected: String,
    search: String,
    descending: bool,
    editor: Option<Editor>,
    editor_doc: Option<Weak<Drawing>>,
    message: Option<String>,
}

#[derive(Clone)]
enum Editor {
    New { name: String, description: String, pattern: String },
    Edit { original: Linetype, description: String, pattern: String },
    Rename { original: Linetype, name: String },
    Delete(Linetype),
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
    !name.is_empty() && name.trim() == name && name.len() <= 255 && !name.chars().any(|c| c.is_control() || "<>/\\\":;?*|,=`".contains(c))
}

fn valid_description(description: &str) -> bool {
    description.len() <= 255 && !description.chars().any(char::is_control)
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
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width().max(1.0), 72.0), Sense::hover());
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::Image);
        node.set_label(crate::tl!("Pattern preview (normalized)"));
    });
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

fn editor(ui: &mut egui::Ui, editor: &mut Editor, drawing: &Drawing, current: bool) -> (Option<Action>, bool) {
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
            let allowed = exact_name(name.trim())
                && !reserved(name.trim())
                && drawing.linetypes.colliding(name.trim()).is_none()
                && valid_description(description);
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
            let unchanged = current && drawing.linetype(&original.name) == Some(&*original);
            if !current {
                ui.label(crate::tl!("The drawing changed. Cancel and reopen the editor."));
            } else if !unchanged {
                ui.label(crate::tl!("The definition changed. Cancel and reopen the editor."));
            }
            if ui
                .add_enabled(
                    unchanged && valid_description(description) && (is_complex || parsed.is_some() || *pattern == pattern_text(original)),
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
                && current
                && drawing.linetype(&original.name) == Some(&*original)
                && drawing.linetypes.colliding_on_rename(&original.name, target).is_none();
            if !current {
                ui.label(crate::tl!("The drawing changed. Cancel and reopen the editor."));
            } else if drawing.linetype(&original.name) != Some(&*original) {
                ui.label(crate::tl!("The definition changed. Cancel and reopen the editor."));
            }
            if ui.add_enabled(allowed, egui::Button::new(crate::tl!("Rename"))).clicked() {
                action = Some(Action::new("linetype", json!({"rename":{"from":original.name,"to":target}})).select(target.into()).finish());
            }
        }
        Editor::Delete(original) => {
            ui.heading(crate::tl!("Delete linetype"));
            ui.label(&original.name);
            ui.label(crate::tl!("Only unused linetypes can be deleted."));
            let unchanged = current && drawing.linetype(&original.name) == Some(&*original);
            if !current {
                ui.label(crate::tl!("The drawing changed. Cancel and reopen the editor."));
            } else if !unchanged {
                ui.label(crate::tl!("The definition changed. Cancel and reopen the editor."));
            }
            if ui.add_enabled(unchanged, egui::Button::new(crate::tl!("Delete"))).clicked() {
                action = Some(Action::new("linetype", json!({"delete":original.name})).finish());
            }
        }
    }
    if ui.button(crate::tl!("Cancel")).clicked() {
        cancel = true;
    }
    (action, cancel)
}

impl State {
    fn edit_existing(&mut self, editor: Editor, doc: &Arc<Drawing>) {
        self.editor = Some(editor);
        // Holding a weak reference makes copy-on-write edits change identity even when the
        // drawing had no other strong reference. Equal replacement records cannot match it.
        self.editor_doc = Some(Arc::downgrade(doc));
        self.message = None;
    }

    fn editor_is_current(&self, doc: &Arc<Drawing>) -> bool {
        self.editor_doc.as_ref().is_none_or(|original| original.ptr_eq(&Arc::downgrade(doc)))
    }

    fn activate(&mut self, context: Option<(u64, u64)>, current: String) {
        if self.drawing != context {
            *self = Self { drawing: context, epoch: self.epoch.wrapping_add(1), selected: current, ..Default::default() };
        }
    }
}

fn apply_actions(app: &mut CadApp, state: &mut State, actions: Vec<Action>) {
    if !actions.is_empty() {
        state.message = None;
    }
    for action in actions {
        if action.close_editor && !app.session.state().is_ok_and(|doc| state.editor_is_current(&doc.doc)) {
            state.message = Some(crate::tl!("The drawing changed. Cancel and reopen the editor.").to_string());
            continue;
        }
        match app.run(action.cmd, action.params) {
            Ok(_) => {
                if let Some(name) = action.select {
                    state.selected = name;
                }
                if action.close_editor {
                    state.editor = None;
                    state.editor_doc = None;
                }
            }
            Err(error) => {
                if let Some(message) = &mut state.message {
                    message.push('\n');
                    message.push_str(&error);
                } else {
                    state.message = Some(error);
                }
            }
        }
    }
}

/// Preserve the compact display only if it represents the stored scale exactly.
fn fmt_scale(value: f64) -> String {
    let shown = super::fmt_num(value);
    if value > 0.0 && shown == "0" {
        format!("{value:e}")
    } else if value > 0.0 && !shown.parse::<f64>().is_ok_and(|parsed| parsed == value) {
        value.to_string()
    } else {
        shown
    }
}

fn scale_field(ui: &mut egui::Ui, id: impl egui::AsIdSalt, value: f64, label: &str, draft: &mut Option<String>) -> Option<Result<f64, ()>> {
    let label = ui.label(label);
    let id = ui.make_persistent_id(id);
    crate::parametric::retained_expr_commit(ui, id, &fmt_scale(value), Some(label.id), draft)
        .map(|text| text.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0).ok_or(()))
}

pub(crate) fn panel(app: &mut CadApp, ui: &mut egui::Ui, raised: bool) {
    let ctx = ui.ctx().clone();
    let Ok(doc) = app.session.state() else {
        ui.label(crate::tl!("Open a drawing first."));
        return;
    };
    let drawing = doc.doc.as_ref();
    let context = Some((doc.uid, doc.editor_epoch()));
    let current = drawing.header.str("CELTYPE", "ByLayer");
    let global = drawing.header.f64("LTSCALE", 1.0);
    let entity = drawing.header.f64("CELTSCALE", 1.0);
    let mut state: State = super::temp(&ctx, STATE).unwrap_or_default();
    state.activate(context, current.clone());
    let scope = (context, state.epoch);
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
    let mut actions = Vec::new();
    let mut invalid_scale = false;
    let mut import = false;
    egui::ScrollArea::vertical().id_salt("linetype_manager").auto_shrink([false, false]).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let load = Button::new(crate::tl!("Load...")).show(ui);
            Menu::new(crate::tl!("Load...")).id_salt("linetype_library").opened_by(&load, Trigger::Click).show(ui, |ui, _| {
                if library.is_empty() {
                    Text::new(crate::tl!("Every library linetype is loaded.")).show(ui);
                } else if MenuItem::new(crate::tl!("All")).show(ui).ran {
                    actions.push(Action::new("linetype", json!({"load":"*"})));
                }
                for lt in &library {
                    if MenuItem::new(lt.name.clone()).show(ui).ran {
                        actions.push(Action::new("linetype", json!({"load":lt.name})).select(lt.name.clone()));
                    }
                }
            });
            if ui.add_enabled(app.services.pick_open.is_some(), egui::Button::new(crate::tl!("From File..."))).clicked() {
                import = true;
            }
            if ui.add_enabled(state.editor.is_none(), egui::Button::new(crate::tl!("New..."))).clicked() {
                state.editor = Some(Editor::New { name: String::new(), description: String::new(), pattern: "10, -5".into() });
                state.editor_doc = None;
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
                    actions.push(Action::new("linetype", json!({"current":name})));
                }
            }
        });
        crate::dialogs::rule(ui);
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
                actions.push(Action::new("linetype", json!({"current":state.selected})));
            }
            if ui.add_enabled(editable, egui::Button::new(crate::tl!("Edit..."))).clicked()
                && let Some(lt) = lt
            {
                state.edit_existing(Editor::Edit { original: lt.clone(), description: lt.description.clone(), pattern: pattern_text(lt) }, &doc.doc);
            }
            if ui.add_enabled(editable, egui::Button::new(crate::tl!("Rename..."))).clicked()
                && let Some(lt) = lt
            {
                state.edit_existing(Editor::Rename { original: lt.clone(), name: lt.name.clone() }, &doc.doc);
            }
            if ui.add_enabled(editable && !current.eq_ignore_ascii_case(&state.selected), egui::Button::new(crate::tl!("Delete"))).clicked()
                && let Some(lt) = lt
            {
                state.edit_existing(Editor::Delete(lt.clone()), &doc.doc);
            }
        });
        let editor_current = state.editor_is_current(&doc.doc);
        if let Some(edit) = &mut state.editor {
            crate::dialogs::rule(ui);
            let (next, cancel) = editor(ui, edit, drawing, editor_current);
            if let Some(next) = next {
                actions.push(next);
            }
            if cancel {
                state.editor = None;
                state.editor_doc = None;
                state.message = None;
            }
        }
        if let Some(message) = &state.message {
            let response = ui.label(message);
            ui.ctx().accesskit_node_builder(response.id, |node| node.set_live(egui::accesskit::Live::Polite));
        }
        crate::dialogs::rule(ui);
        if let Some(v) = scale_field(ui, ("global_linetype_scale", scope), global, crate::tl!("Global scale factor"), &mut state.global_draft) {
            match v {
                Ok(v) => actions.push(Action::new("ltscale", json!({"scale":v}))),
                Err(()) => invalid_scale = true,
            }
        }
        if let Some(v) = scale_field(ui, ("current_linetype_scale", scope), entity, crate::tl!("Current object scale"), &mut state.current_draft) {
            match v {
                Ok(v) => actions.push(Action::new("setvar", json!({"name":"CELTSCALE","value":v}))),
                Err(()) => invalid_scale = true,
            }
        }
    });
    apply_actions(app, &mut state, actions);
    if invalid_scale {
        let error = crate::tl!("Scale must be a finite positive number.");
        if let Some(message) = &mut state.message {
            message.push('\n');
            message.push_str(error);
        } else {
            state.message = Some(error.to_string());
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
    fn linetype_manager_discards_drafts_across_drawing_switches() {
        let mut state = State::default();
        state.activate(Some((1, 0)), "ByLayer".into());
        state.global_draft = Some("9".into());
        state.current_draft = Some("5".into());
        state.editor = Some(Editor::New { name: "OLD".into(), description: String::new(), pattern: "1,-1".into() });
        let original_epoch = state.epoch;
        state.activate(Some((2, 0)), "ByBlock".into());
        assert_eq!(state.selected, "ByBlock");
        assert!(state.global_draft.is_none() && state.current_draft.is_none() && state.editor.is_none());
        state.activate(Some((1, 0)), "ByLayer".into());
        assert!(state.global_draft.is_none() && state.current_draft.is_none());
        assert_ne!(state.epoch, original_epoch);
    }

    #[test]
    fn linetype_manager_discards_drafts_after_block_editor_context_changes() {
        let mut state = State::default();
        state.activate(Some((1, 0)), "ByLayer".into());
        state.activate(Some((1, 1)), "ByLayer".into());
        state.editor = Some(Editor::New { name: "BLOCK_ONLY".into(), description: String::new(), pattern: "1,-1".into() });
        state.global_draft = Some("7".into());
        let epoch = state.epoch;
        state.activate(Some((1, 2)), "ByLayer".into());
        assert!(state.editor.is_none() && state.global_draft.is_none());
        assert_ne!(state.epoch, epoch);
    }

    #[test]
    fn linetype_manager_small_positive_scale_stays_positive() {
        for value in [0.00001, 0.000001, 0.00006, 1.23456, 1e-30] {
            assert_eq!(fmt_scale(value).parse::<f64>().unwrap(), value);
        }
        assert_eq!(fmt_scale(1.25), "1.25");
    }

    #[test]
    fn linetype_manager_refuses_actions_on_an_identically_recreated_definition() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let definition = json!({"define":{"name":"CUSTOM","pattern":[10,-5]}});
        app.run("linetype", definition.clone()).unwrap();
        let original = app.session.doc().unwrap().linetype("CUSTOM").unwrap().clone();
        let mut state = State::default();
        for params in [
            json!({"define":{"name":"CUSTOM","replace":true,"description":"Stale"}}),
            json!({"rename":{"from":"CUSTOM","to":"RENAMED"}}),
            json!({"delete":"CUSTOM"}),
        ] {
            state.edit_existing(Editor::Delete(original.clone()), &app.session.state().unwrap().doc);
            assert!(state.editor_is_current(&app.session.state().unwrap().doc));
            app.run("linetype", json!({"delete":"CUSTOM"})).unwrap();
            app.run("linetype", definition.clone()).unwrap();
            assert_eq!(app.session.doc().unwrap().linetype("CUSTOM"), Some(&original));
            assert!(!state.editor_is_current(&app.session.state().unwrap().doc));
            apply_actions(&mut app, &mut state, vec![Action::new("linetype", params).finish()]);
            assert!(state.message.is_some());
            assert_eq!(app.session.doc().unwrap().linetype("CUSTOM"), Some(&original));
            assert!(app.session.doc().unwrap().linetype("RENAMED").is_none());
        }
        state.edit_existing(Editor::Delete(original), &app.session.state().unwrap().doc);
        apply_actions(&mut app, &mut state, vec![Action::new("linetype", json!({"delete":"CUSTOM"})).finish()]);
        assert!(app.session.doc().unwrap().linetype("CUSTOM").is_none());
        assert!(state.editor.is_none());
    }

    #[test]
    fn linetype_manager_runs_editor_and_scale_actions_without_losing_errors() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let mut state = State::default();
        apply_actions(
            &mut app,
            &mut state,
            vec![
                Action::new("linetype", json!({"define":{"name":"CUSTOM","pattern":[10,-5]}})).finish(),
                Action::new("ltscale", json!({"scale":2.0})),
            ],
        );
        assert!(app.session.doc().unwrap().linetype("CUSTOM").is_some());
        assert_eq!(app.session.doc().unwrap().header.f64("LTSCALE", 1.0), 2.0);
        assert!(state.message.is_none());
        apply_actions(
            &mut app,
            &mut state,
            vec![
                Action::new("linetype", json!({"define":{"name":"CUSTOM","pattern":[3,-1]}})),
                Action::new("setvar", json!({"name":"CELTSCALE","value":3.0})),
            ],
        );
        assert!(state.message.is_some());
        assert_eq!(app.session.doc().unwrap().header.f64("CELTSCALE", 1.0), 3.0);
    }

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
